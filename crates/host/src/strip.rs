//! The session's option chains, and what the front one says about carry and the
//! smile, for which a position's own legs are too few.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use griddle_api as api;
use griddle_core as core;
use griddle_pricing as pricing;
use griddle_schwab as broker;

use crate::{Result, market, now, session::Session};

/// How old a chain may be for carry and the smile.
const TTL: Duration = Duration::from_secs(60);
/// An analysis does without after this long, and then for `RETRY`.
const WAIT: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ChainKey {
    pub symbol: String,
    pub root: String,
    pub date: chrono::NaiveDate,
}

pub(crate) struct Chain {
    pub data: broker::OptionChain,
    pub read_at: i64,
    read: Instant,
}

#[derive(Default)]
pub(crate) struct Chains {
    held: Mutex<HashMap<ChainKey, Arc<Chain>>>,
    /// Reads take turns, and never keep a chain already held from being used.
    reading: tokio::sync::Mutex<()>,
    /// The last front chain an analysis went without.
    missed: Mutex<Option<(ChainKey, Instant)>>,
}

impl Chains {
    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<ChainKey, Arc<Chain>>> {
        // Each access leaves the map whole, so a panic elsewhere does no harm.
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        held.retain(|_, chain| chain.read.elapsed() < TTL);
        held
    }

    fn get(&self, key: &ChainKey, max_age: Duration) -> Option<Arc<Chain>> {
        self.held()
            .get(key)
            .filter(|chain| chain.read.elapsed() < max_age)
            .cloned()
    }
}

impl Session {
    /// Reads wait for each other, as Schwab's client refuses a second at once.
    pub(crate) async fn chain(&self, key: &ChainKey, max_age: Duration) -> Result<Arc<Chain>> {
        if let Some(chain) = self.chains.get(key, max_age) {
            return Ok(chain);
        }
        let _turn = self.chains.reading.lock().await;
        // Another reader may have fetched it meanwhile.
        if let Some(chain) = self.chains.get(key, max_age) {
            return Ok(chain);
        }
        let data = self
            .broker
            .option_chain(broker::ChainQuery {
                symbol: &key.symbol,
                from_date: key.date,
                to_date: key.date,
                side: None,
                strike_count: None,
                root: Some(&key.root),
            })
            .await?;
        let chain = Arc::new(Chain {
            data,
            read_at: now(),
            read: Instant::now(),
        });
        self.chains.held().insert(key.clone(), chain.clone());
        Ok(chain)
    }

    /// The chain of the first leg to expire, or None when it is slow or fails.
    pub(crate) async fn front_chain(&self, ticket: &api::OrderTicket) -> Option<Arc<Chain>> {
        let (date, _, root) = ticket
            .legs
            .iter()
            .filter_map(|leg| {
                let (_, parsed) = market::osi(&leg.symbol).ok()?;
                let info = core::root_info(parsed.root).ok()?;
                let after_open = info.settlement == core::Settlement::Pm;
                Some((
                    market::market_date(parsed.date)?,
                    after_open,
                    market::root(parsed),
                ))
            })
            .min()?;
        if date < market::eastern_date(now())? {
            return None;
        }
        let key = ChainKey {
            symbol: ticket.symbol.clone(),
            root,
            date,
        };
        if let Some(chain) = self.chains.get(&key, TTL) {
            return Some(chain);
        }
        let missed = self.chains.missed.lock().ok()?.clone();
        if missed.is_some_and(|(missed, at)| missed == key && at.elapsed() < RETRY) {
            return None;
        }
        if let Ok(Ok(chain)) = tokio::time::timeout(WAIT, self.chain(&key, TTL)).await {
            return Some(chain);
        }
        *self.chains.missed.lock().ok()? = Some((key, Instant::now()));
        None
    }
}

/// Read from one chain with its own spot and time, so that a later move in spot
/// does not pass for carry.
pub(crate) struct Strip {
    /// For the legs' pricing. None when parity gives no plausible rate.
    pub carry: Option<pricing::Rates>,
    /// For the smile and the probability: puts parity's forward at any horizon.
    pub forward: pricing::Rates,
    /// (strike, IV), out of the money, strikes ascending.
    pub smile: Vec<(f64, f64)>,
}

struct Row {
    strike: f64,
    side: pricing::Side,
    mid: f64,
}

impl Strip {
    /// `at` is when the chain's prices were current.
    pub fn new(chain: &Chain, at: i64, settlement_at: i64, american: bool) -> Option<Self> {
        let spot = chain
            .data
            .underlying_price
            .filter(|spot| spot.is_finite() && *spot > 0.0)?;
        let years = pricing::years_to_expiry(at, settlement_at);
        if years <= 0.0 {
            return None;
        }
        // The client has already dropped every other root and date.
        let mut rows: Vec<_> = chain
            .data
            .contracts
            .iter()
            .filter_map(|raw| {
                let (_, parsed) = market::osi(&raw.symbol).ok()?;
                let bid = raw.bid.and_then(market::price).filter(|bid| *bid > 0);
                let mid = core::quote_midpoint(bid, raw.ask.and_then(market::price))?;
                Some(Row {
                    strike: market::points(parsed.strike),
                    side: if parsed.right == core::Right::Call {
                        pricing::Side::Call
                    } else {
                        pricing::Side::Put
                    },
                    mid: market::points(mid),
                })
            })
            .collect();
        rows.sort_by(|left, right| left.strike.total_cmp(&right.strike));
        let pairs: Vec<_> = rows
            .chunk_by(|left, right| left.strike == right.strike)
            .filter_map(|same| {
                let mid = |side| same.iter().find(|row| row.side == side).map(|row| row.mid);
                Some(pricing::ParityPair {
                    strike: same[0].strike,
                    call_mid: mid(pricing::Side::Call)?,
                    put_mid: mid(pricing::Side::Put)?,
                })
            })
            .collect();
        let carry = (!american)
            .then(|| pricing::chain_carry(spot, years, &pairs))
            .flatten()
            .map(|risk_free| pricing::Rates {
                risk_free,
                dividend: 0.0,
            });
        let base = carry.or_else(|| pricing::select_rates(None, american, spot, years, &[]))?;
        let forward = pricing::forward_rates(spot, years, base, &pairs);
        let smile = rows
            .iter()
            .filter(|row| (row.side == pricing::Side::Call) == (row.strike >= spot))
            .filter_map(|row| {
                let valuation = pricing::Valuation {
                    side: row.side,
                    spot,
                    strike: row.strike,
                    years,
                    rates: forward,
                };
                Some((row.strike, pricing::implied_volatility(valuation, row.mid)?))
            })
            .collect();
        Some(Self {
            carry,
            forward,
            smile,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain priced at 20% IV with the given rates, quoted against `shown`.
    fn chain(root: &str, days: f64, rates: pricing::Rates, spot: f64, shown: f64) -> (Chain, i64) {
        let read_at = 1_893_456_000_000;
        let settles = read_at + (days * 86_400_000.0) as i64;
        let mut contracts = Vec::new();
        for strike in 400..=600 {
            for (letter, side, option) in [
                ('C', pricing::Side::Call, broker::OptionSide::Call),
                ('P', pricing::Side::Put, broker::OptionSide::Put),
            ] {
                let valuation = pricing::Valuation {
                    side,
                    spot,
                    strike: f64::from(strike),
                    years: pricing::years_to_expiry(read_at, settles),
                    rates,
                };
                let price = market::points(pricing::black_scholes(valuation, 0.2).unwrap());
                contracts.push(broker::OptionContract {
                    symbol: format!("{root:6}300118{letter}{:08}", strike * 1000),
                    root: root.to_owned(),
                    side: option,
                    strike: f64::from(strike),
                    expiration_date: chrono::NaiveDate::from_ymd_opt(2030, 1, 18).unwrap(),
                    settlement_type: None,
                    exercise_type: None,
                    multiplier: None,
                    bid: Some(price - 0.01),
                    ask: Some(price + 0.01),
                    last: None,
                    mark: None,
                    volatility: None,
                    delta: None,
                    gamma: None,
                    theta: None,
                    vega: None,
                    rho: None,
                    open_interest: None,
                    total_volume: None,
                });
            }
        }
        let data = broker::OptionChain {
            symbol: root.to_owned(),
            underlying_price: Some(shown),
            contracts,
        };
        let chain = Chain {
            data,
            read_at,
            read: Instant::now(),
        };
        (chain, settles)
    }

    #[test]
    fn a_wrong_rate_or_spot_leaves_no_step_in_the_smile() {
        let rates = |risk_free, dividend| pricing::Rates {
            risk_free,
            dividend,
        };
        for (root, american, days, true_rates, shown) in [
            ("SPXW", false, 7.0, rates(0.045, 0.0), 500.0),
            // Dividends, for which the American rate of 5% does not allow.
            ("SPY", true, 30.0, rates(0.04, 0.012), 500.0),
            ("SPY", true, 90.0, rates(0.04, 0.035), 500.0),
            // Too short for a rate, with a spot behind the options.
            ("SPXW", false, 0.7, rates(0.045, 0.0), 498.5),
        ] {
            let (chain, settles) = chain(root, days, true_rates, 500.0, shown);
            let strip = Strip::new(&chain, chain.read_at, settles, american).unwrap();
            let years = pricing::years_to_expiry(chain.read_at, settles);
            let chance = |rates, spot, smile: &[(f64, f64)]| {
                pricing::profit_probability(&[(0.0, Some(500.0))], spot, years, rates, smile)
                    .unwrap()
            };
            let actual = chance(strip.forward, shown, &strip.smile);
            let expected = chance(true_rates, 500.0, &[(500.0, 0.2)]);
            assert!(
                (actual - expected).abs() < 0.01,
                "{root} {days}: {actual} {expected}"
            );
            assert_eq!(strip.carry.is_some(), !american && days > 1.0);
        }
    }
}
