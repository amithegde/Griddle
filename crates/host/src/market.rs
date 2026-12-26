use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use axum::{Json, extract::State};
use chrono::{Datelike, NaiveDate, TimeZone, Weekday};
use griddle_api as api;
use griddle_core as core;
use griddle_pricing::quantize;
use griddle_schwab as broker;

use crate::{Failure, Host, Params, Result, now, session::Session, strip};

pub(crate) const FRESH_MS: i64 = 30_000;
const REST_QUOTE_TTL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct RestQuotes {
    entries: BTreeMap<String, (Instant, Option<api::Quote>)>,
    failure: Option<(Instant, broker::Error)>,
}

#[derive(Default)]
pub(crate) struct StreamCache {
    handle: Option<broker::StreamHandle>,
    events: Option<tokio::sync::broadcast::Receiver<broker::StreamEvent>>,
    status: Option<api::StreamState>,
    last_quote: Option<i64>,
    requested: BTreeMap<String, (broker::Subscription, Instant)>,
    /// Keeps the stream told which markets are open; stops with the session.
    hours: tokio::task::JoinSet<()>,
    /// Its token is gone; no new stream may start.
    retired: bool,
}

impl StreamCache {
    /// Stops serving stream data and hands back the streamer to shut down.
    pub(crate) fn retire(&mut self) -> Option<broker::StreamHandle> {
        self.retired = true;
        self.hours.abort_all();
        self.events = None;
        self.requested.clear();
        self.handle.take()
    }

    fn update(&mut self) {
        use api::StreamState;
        use broker::StreamEvent;
        use tokio::sync::broadcast::error::TryRecvError;
        if let Some(events) = &mut self.events {
            loop {
                match events.try_recv() {
                    Ok(StreamEvent::Connected) => self.status = Some(StreamState::Connected),
                    Ok(StreamEvent::Disconnected | StreamEvent::Error { .. }) => {
                        self.status = Some(StreamState::Disconnected)
                    }
                    Ok(StreamEvent::QuoteUpdated { .. }) => {
                        self.status = Some(StreamState::Connected);
                        self.last_quote = Some(now());
                    }
                    Err(TryRecvError::Lagged(_)) | Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Closed) => {
                        self.status = Some(StreamState::Disconnected);
                        self.hours.abort_all();
                        self.handle = None;
                        self.events = None;
                        self.requested.clear();
                        break;
                    }
                }
            }
        }
    }

    fn collect(
        &mut self,
        broker: &broker::SchwabClient,
        connected: bool,
        symbols: &[String],
    ) -> BTreeMap<String, api::Quote> {
        self.update();
        let subscriptions: Vec<_> = symbols
            .iter()
            .filter_map(|key| {
                if core::parse_osi(key.as_bytes()).is_ok() {
                    broker::Subscription::option(key).ok()
                } else {
                    broker::Subscription::equity(key).ok()
                }
            })
            .collect();
        if subscriptions.is_empty() || !connected || self.retired {
            return BTreeMap::new();
        }
        if self.handle.is_none()
            && let Ok(handle) = broker.start_stream()
        {
            self.events = Some(handle.events());
            self.hours
                .spawn(follow_market_hours(broker.clone(), handle.clone()));
            self.handle = Some(handle);
            self.status = Some(api::StreamState::Connecting);
        }
        let Some(handle) = &self.handle else {
            return BTreeMap::new();
        };
        let expired: Vec<_> = self
            .requested
            .values()
            .filter(|(_, seen)| seen.elapsed() > Duration::from_secs(60))
            .map(|(subscription, _)| subscription.clone())
            .collect();
        let _ = handle.unsubscribe(&expired);
        for old in expired {
            self.requested.remove(old.symbol());
        }
        subscriptions
            .into_iter()
            .filter_map(|sub| {
                let key = sub.symbol().to_owned();
                if let Some((_, seen)) = self.requested.get_mut(&key) {
                    *seen = Instant::now();
                } else if handle.subscribe([sub.clone().optional()]).is_ok() {
                    self.requested
                        .insert(key.clone(), (sub.clone(), Instant::now()));
                }
                let quote = handle.quote(sub.service(), &key)?;
                let mut quote = stream_quote(quote, api::FeedStatus::Live);
                quote.symbol.clone_from(&key);
                Some((key, quote))
            })
            .collect()
    }

    fn snapshot(&self, symbol: &str) -> Option<api::Quote> {
        let (sub, _) = self.requested.get(symbol)?;
        let quote = self.handle.as_ref()?.snapshot(sub.service(), symbol)?;
        // An old quote is stale, whether or not its feed runs late.
        let feed = if quote.delayed == Some(true) && quote.is_recent() {
            api::FeedStatus::Delayed
        } else {
            api::FeedStatus::Stale
        };
        let mut quote = stream_quote(quote, feed);
        quote.symbol = symbol.to_owned();
        Some(quote)
    }
}

impl Session {
    /// Reads existing option subscriptions without adding or extending them.
    pub(crate) fn streaming_prices(&self, symbols: &[String]) -> BTreeMap<String, api::Quote> {
        let Ok(cache) = self.market.lock() else {
            return BTreeMap::new();
        };
        let Some(handle) = &cache.handle else {
            return BTreeMap::new();
        };
        symbols
            .iter()
            .filter_map(|key| {
                let quote = handle.quote(broker::StreamService::Options, key)?;
                let mut quote = stream_quote(quote, api::FeedStatus::Live);
                quote.symbol.clone_from(key);
                Some((key.clone(), quote))
            })
            .collect()
    }

    /// Reads broker quotes keyed by Griddle's canonical symbols.
    pub(crate) async fn rest_prices(
        &self,
        symbols: &[&str],
    ) -> std::result::Result<BTreeMap<String, api::Quote>, broker::Error> {
        let quotes = self
            .broker
            .quotes(broker::QuoteQuery {
                symbols,
                ..Default::default()
            })
            .await?;
        let captured = now();
        Ok(quotes
            .into_iter()
            .filter_map(|(key, quote)| {
                let key = quote_symbol(&key).ok()?;
                if !symbols.contains(&key.as_str()) {
                    return None;
                }
                let price = rest_quote(&key, &quote, captured)?;
                Some((key, price))
            })
            .collect())
    }

    pub(crate) fn stream_status(&self) -> api::StreamStatus {
        let mut cache = self
            .market
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.update();
        api::StreamStatus {
            state: cache.status.unwrap_or(api::StreamState::Idle),
            last_quote_at: cache.last_quote,
        }
    }

    pub(crate) async fn auth(&self) -> api::AuthStatus {
        let result = self.broker.auth_status().await;
        let (state, access, refresh) = match result {
            Ok(auth) => (
                if auth.authorization_required {
                    api::AuthState::AuthorizationRequired
                } else {
                    api::AuthState::Authorized
                },
                auth.access_expires_at.map(|date| date.timestamp_millis()),
                auth.refresh_expires_at.map(|date| date.timestamp_millis()),
            ),
            Err(broker::Error::AuthorizationRequired) => {
                (api::AuthState::AuthorizationRequired, None, None)
            }
            Err(_) => (api::AuthState::Unavailable, None, None),
        };
        api::AuthStatus {
            state,
            access_token_expires_at: access,
            refresh_token_expires_at: refresh,
        }
    }

    pub(crate) async fn quote_data(&self, symbols: &[String]) -> Result<api::QuotesResponse> {
        let stream = || {
            self.market
                .lock()
                .map_err(|_| Failure::internal())
                .map(|mut cache| cache.collect(&self.broker, self.store.has_grant(), symbols))
        };
        let mut found = stream()?;
        if found.len() != symbols.len() {
            let mut rest = self.rest_quotes.lock().await;
            found = stream()?;
            self.fill_rest_quotes(symbols, &mut found, &mut rest)
                .await?;
        }
        let unavailable_symbols = symbols
            .iter()
            .filter(|key| !found.contains_key(key.as_str()))
            .cloned()
            .collect();
        Ok(api::QuotesResponse {
            captured_at: now(),
            quotes: symbols.iter().filter_map(|key| found.remove(key)).collect(),
            unavailable_symbols,
        })
    }

    async fn fill_rest_quotes(
        &self,
        symbols: &[String],
        found: &mut BTreeMap<String, api::Quote>,
        rest: &mut RestQuotes,
    ) -> Result<()> {
        rest.entries
            .retain(|_, (time, _)| time.elapsed() < REST_QUOTE_TTL);
        if rest
            .failure
            .as_ref()
            .is_some_and(|(time, _)| time.elapsed() >= REST_QUOTE_TTL)
        {
            rest.failure = None;
        }
        let missing: Vec<_> = symbols
            .iter()
            .map(String::as_str)
            .filter(|key| !found.contains_key(*key) && !rest.entries.contains_key(*key))
            .collect();
        if !missing.is_empty() && rest.failure.is_none() {
            let result = self.rest_prices(&missing).await;
            match result {
                Ok(mut quotes) => {
                    let at = Instant::now();
                    for key in missing {
                        if rest.entries.len() >= 2_000 {
                            rest.entries.pop_first();
                        }
                        rest.entries
                            .insert(key.to_owned(), (at, quotes.remove(key)));
                    }
                }
                Err(error) => rest.failure = Some((Instant::now(), error)),
            }
        }
        let mut cache = self.market.lock().map_err(|_| Failure::internal())?;
        found.extend(cache.collect(&self.broker, self.store.has_grant(), symbols));
        for key in symbols {
            if !found.contains_key(key)
                && let Some(quote) = rest
                    .entries
                    .get(key)
                    .and_then(|(_, quote)| quote.clone())
                    .or_else(|| cache.snapshot(key))
            {
                found.insert(key.clone(), quote);
            }
        }
        if found.is_empty()
            && let Some((_, error)) = &rest.failure
        {
            return Err(error.clone().into());
        }
        Ok(())
    }
}

pub(crate) fn underlying(symbol: &str) -> Result<String> {
    let upper = symbol.trim().to_ascii_uppercase();
    let bare = upper.strip_prefix('$').unwrap_or(&upper);
    if bare.is_empty()
        || bare.len() > 12
        || !bare
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'/'))
    {
        return Err(Failure::invalid("Invalid underlying symbol"));
    }
    Ok(match bare {
        "SPX" | "SPXW" | "SPXO" => "$SPX".into(),
        "NDX" | "NDXP" => "$NDX".into(),
        "RUT" | "RUTW" => "$RUT".into(),
        "VIX" | "VIXW" => "$VIX".into(),
        "XSP" | "DJX" | "OEX" => format!("\u{24}{bare}"),
        _ => upper,
    })
}

pub(crate) fn root_underlying(root: &str) -> String {
    underlying(root).unwrap_or_else(|_| root.to_owned())
}

pub(crate) fn osi(symbol: &str) -> Result<(String, core::OptionSymbol)> {
    let text = symbol.trim().to_ascii_uppercase();
    let parsed =
        core::parse_osi(text.as_bytes()).map_err(|_| Failure::invalid("Invalid option symbol"))?;
    let padded = core::format_osi(parsed).map_err(|_| Failure::invalid("Invalid option symbol"))?;
    Ok((
        String::from_utf8(padded.to_vec()).map_err(|_| Failure::internal())?,
        parsed,
    ))
}

pub(crate) fn root(parsed: core::OptionSymbol) -> String {
    String::from_utf8_lossy(&parsed.root).trim_end().to_owned()
}

fn quote_symbol(symbol: &str) -> Result<String> {
    if symbol.trim().len() >= 16 {
        return osi(symbol).map(|(symbol, _)| symbol);
    }
    underlying(symbol)
}

/// API units as points.
pub(crate) fn points(ticks: i64) -> f64 {
    ticks as f64 / 10_000.0
}

pub(crate) fn price(points: f64) -> Option<i64> {
    if points < 0.0 {
        return None;
    }
    quantize(points)
}

fn spot_price(
    last: Option<i64>,
    mark: Option<i64>,
    bid: Option<i64>,
    ask: Option<i64>,
) -> Option<i64> {
    [last, mark, core::quote_midpoint(bid, ask)]
        .into_iter()
        .flatten()
        .find(|value| *value > 0)
}

fn iv(percent: Option<f64>) -> Option<f64> {
    percent
        .filter(|value| (0.01..=500.0).contains(value))
        .map(|value| value / 100.0)
}

fn delta(value: Option<f64>) -> Option<f64> {
    value.filter(|value| (-1.0..=1.0).contains(value))
}

/// Schwab sends -999 for a value it does not have.
fn reported(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value != -999.0)
}

fn count(value: Option<i64>) -> Option<u64> {
    value.and_then(|value| u64::try_from(value).ok())
}

fn stream_quote(quote: broker::StreamQuote, feed: api::FeedStatus) -> api::Quote {
    let field = |number| {
        quote
            .fields
            .get(&number)
            .and_then(serde_json::Value::as_f64)
    };
    let whole = |number| {
        quote
            .fields
            .get(&number)
            .and_then(serde_json::Value::as_u64)
    };
    let (bid, ask) = (quote.bid().and_then(price), quote.ask().and_then(price));
    let options = quote.service == broker::StreamService::Options;
    let option_field = |number| options.then(|| field(number)).flatten();
    let (last, mark) = if options { (4, 37) } else { (3, 33) };
    let last = field(last).and_then(price);
    let mark = field(mark)
        .and_then(price)
        .or_else(|| core::quote_midpoint(bid, ask));
    api::Quote {
        symbol: quote.symbol.clone(),
        bid,
        ask,
        last,
        mark,
        price: spot_price(last, mark, bid, ask),
        change: None,
        change_percent: None,
        implied_volatility: iv(option_field(10)),
        delta: delta(option_field(28)),
        gamma: reported(option_field(29)),
        theta: reported(option_field(30)),
        vega: reported(option_field(31)),
        rho: reported(option_field(32)),
        volume: whole(8),
        open_interest: options.then(|| whole(9)).flatten(),
        quote_at: quote.timestamp_ms(),
        feed,
    }
}

fn rest_quote(key: &str, quote: &broker::Quote, captured_at: i64) -> Option<api::Quote> {
    let prices = quote.quote.as_ref()?;
    let timestamp = quote.timestamp_ms().or_else(|| {
        if key.starts_with('$') {
            prices.trade_time
        } else {
            None
        }
    });
    let feed = match quote.realtime {
        Some(false) => api::FeedStatus::Delayed,
        _ if timestamp.is_some_and(|time| {
            !(-2_000..=FRESH_MS).contains(&captured_at.saturating_sub(time))
        }) =>
        {
            api::FeedStatus::Stale
        }
        Some(true) if timestamp.is_some() => api::FeedStatus::Live,
        _ => api::FeedStatus::Unknown,
    };
    let bid = prices.bid_price.and_then(price);
    let ask = prices.ask_price.and_then(price);
    let last = prices.last_price.and_then(price);
    let mark = prices
        .mark
        .and_then(price)
        .or_else(|| core::quote_midpoint(bid, ask));
    Some(api::Quote {
        symbol: key.to_owned(),
        bid,
        ask,
        last,
        mark,
        price: spot_price(last, mark, bid, ask),
        change: None,
        change_percent: None,
        implied_volatility: iv(prices.volatility),
        delta: delta(prices.delta),
        gamma: reported(prices.gamma),
        theta: reported(prices.theta),
        vega: reported(prices.vega),
        rho: reported(prices.rho),
        volume: count(prices.total_volume),
        open_interest: count(prices.open_interest),
        quote_at: timestamp,
        feed,
    })
}

pub(crate) async fn quotes(
    State(host): State<Host>,
    Params(input): Params<api::QuotesRequest>,
) -> Result<Json<api::QuotesResponse>> {
    let mut seen = BTreeSet::new();
    let symbols = input
        .symbols
        .split(',')
        .map(quote_symbol)
        .collect::<Result<Vec<_>>>()?;
    if symbols.len() > 100 {
        return Err(Failure::invalid("At most 100 quote symbols are allowed"));
    }
    let symbols: Vec<_> = symbols
        .into_iter()
        .filter(|key| seen.insert(key.clone()))
        .collect();
    Ok(Json(host.session().quote_data(&symbols).await?))
}

fn core_date(date: NaiveDate) -> Option<core::Date> {
    Some(core::Date {
        year: date.year().try_into().ok()?,
        month: date.month().try_into().ok()?,
        day: date.day().try_into().ok()?,
    })
}

fn root_info(root: &str) -> Option<core::RootInfo> {
    if !root.is_ascii() || !(1..=6).contains(&root.len()) {
        return None;
    }
    let mut padded = [b' '; 6];
    padded[..root.len()].copy_from_slice(root.as_bytes());
    core::root_info(padded).ok()
}

fn expiry(
    date: NaiveDate,
    root: &str,
    days: Option<u32>,
    close: Option<u16>,
) -> Option<api::Expiration> {
    let info = root_info(root)?;
    Some(api::Expiration {
        key: api::ExpirationKey {
            date: date.to_string(),
            root: root.to_owned(),
            settlement: if info.settlement == core::Settlement::Am {
                api::Settlement::Am
            } else {
                api::Settlement::Pm
            },
        },
        settlement_at: core::settlement_instant(core_date(date)?, info.settlement, close).ok(),
        days_to_expiration: days,
    })
}

pub(crate) fn market_date(date: core::Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year.into(), date.month.into(), date.day.into())
}

pub(crate) fn contract(
    symbol: &str,
    multiplier: Option<f64>,
    close: Option<u16>,
) -> Result<api::OptionContract> {
    let (symbol, parsed) = osi(symbol)?;
    let info = core::root_info(parsed.root).map_err(|_| Failure::invalid("Invalid option root"))?;
    let date = market_date(parsed.date).ok_or_else(|| Failure::invalid("Invalid expiry date"))?;
    let days = days_until(date, now());
    Ok(api::OptionContract {
        symbol,
        expiration: expiry(date, &root(parsed), days, close)
            .ok_or_else(|| Failure::invalid("Invalid expiry"))?,
        strike: parsed.strike,
        right: if parsed.right == core::Right::Call {
            api::OptionRight::Call
        } else {
            api::OptionRight::Put
        },
        multiplier: match multiplier {
            Some(value) => whole_u32(value).filter(|value| *value > 0),
            None => Some(info.default_multiplier),
        },
        price_tick: Some(info.default_tick),
    })
}

pub(crate) fn whole_u32(value: f64) -> Option<u32> {
    (value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value)).then_some(value as u32)
}

fn reported_settlement(value: Option<&str>) -> Option<api::Settlement> {
    match value.map(str::to_ascii_uppercase).as_deref() {
        Some("A" | "AM") => Some(api::Settlement::Am),
        Some("P" | "PM") => Some(api::Settlement::Pm),
        _ => None,
    }
}

fn expiry_root(symbol: &str, expiration: &broker::Expiration) -> Option<&'static str> {
    let standard = reported_settlement(expiration.settlement_type.as_deref())
        .filter(|_| matches!(symbol, "$SPX" | "$NDX" | "$RUT"))
        .map(|settlement| settlement == api::Settlement::Am)
        .or(match expiration.expiration_type.as_deref() {
            Some("S" | "STANDARD") => Some(true),
            Some("W" | "WEEKLY" | "Q" | "QUARTERLY") => Some(false),
            _ => None,
        })
        .or(expiration.standard);
    match (symbol, standard) {
        ("$SPX", Some(true)) => Some("SPX"),
        ("$SPX", Some(false)) => Some("SPXW"),
        ("$NDX", Some(true)) => Some("NDX"),
        ("$NDX", Some(false)) => Some("NDXP"),
        ("$RUT", Some(true)) => Some("RUT"),
        ("$RUT", Some(false)) => Some("RUTW"),
        ("$VIX", Some(false)) => Some("VIXW"),
        ("$VIX", _) => Some("VIX"),
        _ => None,
    }
}

pub(crate) async fn expirations(
    State(host): State<Host>,
    Params(request): Params<api::ExpirationsRequest>,
) -> Result<Json<api::ExpirationsResponse>> {
    let symbol = underlying(&request.symbol)?;
    let session = host.session();
    let today = eastern_date(now()).ok_or_else(Failure::internal)?;
    let mut items = session.broker.expirations(&symbol).await?;
    // Schwab may still list yesterday, and the answer is kept for the day.
    items.retain(|item| item.expiration_date >= today);
    let mut roots_by_date = BTreeMap::<_, BTreeSet<_>>::new();
    // Read one strike per side only when the expiration response lacks roots and series metadata.
    if matches!(symbol.as_str(), "$SPX" | "$NDX" | "$RUT" | "$VIX")
        && items
            .iter()
            .any(|item| item.option_roots.is_empty() && expiry_root(&symbol, item).is_none())
        && let (Some(first), Some(last)) = (items.first(), items.last())
        && let Ok(chain) = session
            .broker
            .option_chain(broker::ChainQuery {
                symbol: &symbol,
                from_date: first.expiration_date,
                to_date: last.expiration_date,
                side: None,
                strike_count: Some(1),
                root: None,
            })
            .await
    {
        for contract in chain.contracts {
            roots_by_date
                .entry(contract.expiration_date)
                .or_default()
                .insert(contract.root);
        }
    }
    let mut output = BTreeMap::new();
    for item in items {
        // Counted on the ET calendar here, whatever Schwab's own count.
        let days = days_until(item.expiration_date, now());
        let settlement = reported_settlement(item.settlement_type.as_deref());
        let roots: BTreeSet<_> = if !item.option_roots.is_empty() {
            item.option_roots
                .into_iter()
                .map(|root| root.trim().to_ascii_uppercase())
                .collect()
        } else if let Some(root) = expiry_root(&symbol, &item) {
            [root.to_owned()].into()
        } else if let Some(roots) = roots_by_date.get(&item.expiration_date) {
            roots.clone()
        } else if !matches!(symbol.as_str(), "$SPX" | "$NDX" | "$RUT") {
            [symbol.trim_start_matches('$').to_owned()].into()
        } else {
            BTreeSet::new()
        };
        for root in roots {
            if root_underlying(&root) == symbol
                && let Some(mut expiration) = expiry(item.expiration_date, &root, days, None)
                && settlement.is_none_or(|settlement| settlement == expiration.key.settlement)
            {
                if item.expiration_date == today {
                    match session.option_session(today, &root).await {
                        OptionSession::Open(Some(close)) => {
                            expiration.settlement_at = expiry(today, &root, days, Some(close))
                                .and_then(|expiry| expiry.settlement_at);
                        }
                        OptionSession::Open(None) => {}
                        OptionSession::Closed => continue,
                        OptionSession::Unavailable => expiration.settlement_at = None,
                    }
                }
                output.insert(
                    (expiration.key.date.clone(), expiration.key.root.clone()),
                    expiration,
                );
            }
        }
    }
    Ok(Json(api::ExpirationsResponse {
        symbol,
        expirations: output.into_values().collect(),
    }))
}

pub(crate) async fn chain(
    State(host): State<Host>,
    Params(request): Params<api::OptionChainRequest>,
) -> Result<Json<api::OptionChainResponse>> {
    let symbol = underlying(&request.symbol)?;
    let date = NaiveDate::parse_from_str(&request.expiration.date, "%Y-%m-%d")
        .ok()
        .filter(|date| date.to_string() == request.expiration.date)
        .ok_or_else(|| Failure::invalid("Invalid expiry date"))?;
    let root = request.expiration.root.to_ascii_uppercase();
    let mut expiration = expiry(date, &root, None, None)
        .filter(|expiry| {
            expiry.key.settlement == request.expiration.settlement
                && root_underlying(&root) == symbol
        })
        .ok_or_else(|| Failure::invalid("Expiry does not match the underlying and settlement"))?;
    let current = host.session();
    let key = strip::ChainKey {
        symbol: symbol.clone(),
        root: root.clone(),
        date,
    };
    let chain = current.chain(&key, Duration::ZERO).await?;
    let result = &chain.data;
    let session = current.option_session(date, &root).await;
    let close = match session {
        OptionSession::Open(close) => close,
        _ => None,
    };
    let contracts: Vec<_> = result
        .contracts
        .iter()
        .filter_map(|raw| {
            let mut contract = contract(&raw.symbol, raw.multiplier, close).ok()?;
            let reported_settlement = reported_settlement(raw.settlement_type.as_deref());
            if contract.expiration.key != expiration.key
                || reported_settlement
                    .is_some_and(|settlement| settlement != expiration.key.settlement)
            {
                return None;
            }
            if !matches!(session, OptionSession::Open(_)) {
                contract.expiration.settlement_at = None;
            }
            let bid = raw.bid.and_then(price);
            let ask = raw.ask.and_then(price);
            let last = raw.last.and_then(price);
            let mark = raw
                .mark
                .and_then(price)
                .or_else(|| core::quote_midpoint(bid, ask));
            let quote = api::Quote {
                symbol: contract.symbol.clone(),
                bid,
                ask,
                last,
                mark,
                price: spot_price(last, mark, bid, ask),
                change: None,
                change_percent: None,
                implied_volatility: raw
                    .volatility
                    .filter(|value| (0.0001..=5.0).contains(value)),
                delta: delta(raw.delta),
                gamma: reported(raw.gamma),
                theta: reported(raw.theta),
                vega: reported(raw.vega),
                rho: reported(raw.rho),
                volume: count(raw.total_volume),
                open_interest: count(raw.open_interest),
                quote_at: None,
                feed: api::FeedStatus::Unknown,
            };
            Some(api::ChainContract {
                contract,
                quote: Some(quote),
            })
        })
        .collect();
    if let Some(first) = contracts.first() {
        expiration = first.contract.expiration.clone();
    } else {
        expiration.settlement_at = match session {
            OptionSession::Open(close) => {
                expiry(date, &root, None, close).and_then(|expiry| expiry.settlement_at)
            }
            _ => None,
        };
    }
    let underlying_quote = current
        .quote_data(std::slice::from_ref(&symbol))
        .await
        .ok()
        .and_then(|response| response.quotes.into_iter().next())
        .or_else(|| {
            let last = result
                .underlying_price
                .and_then(price)
                .filter(|value| *value > 0);
            Some(api::Quote {
                symbol: symbol.clone(),
                bid: None,
                ask: None,
                last,
                mark: None,
                price: last,
                change: None,
                change_percent: None,
                implied_volatility: None,
                delta: None,
                gamma: None,
                theta: None,
                vega: None,
                rho: None,
                volume: None,
                open_interest: None,
                quote_at: None,
                feed: api::FeedStatus::Unknown,
            })
            .filter(|quote| quote.last.is_some())
        });
    Ok(Json(api::OptionChainResponse {
        symbol,
        expiration,
        captured_at: now(),
        underlying_quote,
        contracts,
    }))
}

pub(crate) enum OptionSession {
    Open(Option<u16>),
    Closed,
    Unavailable,
}

pub(crate) fn eastern_date(time: i64) -> Option<NaiveDate> {
    chrono_tz::America::New_York
        .timestamp_millis_opt(time)
        .single()
        .map(|time| time.date_naive())
}

/// How often the streamer is told again which markets are open. Schwab's hours
/// are cached by the client, so this seldom asks it.
const MARKET_CHECK: Duration = Duration::from_secs(30);

/// Every hours request names the same markets, so that all share one cache entry.
pub(crate) const MARKETS: [&str; 2] = ["equity", "option"];

/// While a market is open the streamer treats a feed without quotes as stale.
async fn follow_market_hours(broker: broker::SchwabClient, stream: broker::StreamHandle) {
    loop {
        let markets = match eastern_date(now()) {
            Some(today) => broker.market_hours(&MARKETS, today).await.ok(),
            None => None,
        };
        // Unknown hours count as closed, so that no feed is wrongly cleared.
        stream.set_market_activity(markets.map_or_else(Default::default, |markets| {
            market_activity(&markets, chrono::Utc::now())
        }));
        tokio::time::sleep(MARKET_CHECK).await;
    }
}

/// The regular sessions under way at `now`.
fn market_activity(
    markets: &broker::Markets,
    now: chrono::DateTime<chrono::Utc>,
) -> broker::MarketActivity {
    let open = |market: &str, product: &str| {
        markets
            .get(market)
            .and_then(|products| products.get(product))
            .and_then(|hours| hours.session_hours.as_ref())
            .and_then(|hours| hours.regular_market.as_deref())
            .is_some_and(|sessions| {
                sessions
                    .iter()
                    .any(|session| session.start <= now && now < session.end)
            })
    };
    broker::MarketActivity {
        equities_open: open("equity", "EQ"),
        equity_options_open: open("option", "EQO"),
        index_options_open: open("option", "IND"),
    }
}

/// Calendar days from the ET date of `now` to `date`; None once it has passed.
fn days_until(date: NaiveDate, now: i64) -> Option<u32> {
    u32::try_from((date - eastern_date(now)?).num_days()).ok()
}

impl Session {
    pub(crate) async fn option_session(&self, date: NaiveDate, root: &str) -> OptionSession {
        if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            return OptionSession::Closed;
        }
        let Ok(markets) = self.broker.market_hours(&MARKETS, date).await else {
            return OptionSession::Unavailable;
        };
        option_session_from_hours(&markets, date, root)
    }
}

/// The reported regular windows. Empty means Schwab reported a closed product.
/// A missing or incomplete product gives no permission to collect its quotes.
pub(crate) fn option_windows<'a>(
    markets: &'a broker::Markets,
    root: &str,
) -> Option<&'a [broker::MarketSession]> {
    let class = if root_info(root)?.cash_settled {
        "IND"
    } else {
        "EQO"
    };
    option_product_windows(markets, class)
}

pub(crate) fn option_product_windows<'a>(
    markets: &'a broker::Markets,
    class: &str,
) -> Option<&'a [broker::MarketSession]> {
    let hours = markets.get("option")?.get(class)?;
    let windows = hours
        .session_hours
        .as_ref()
        .and_then(|hours| hours.regular_market.as_deref())
        .unwrap_or_default();
    (!windows.is_empty() || !hours.is_open).then_some(windows)
}

pub(crate) fn option_session_from_hours(
    markets: &broker::Markets,
    date: NaiveDate,
    root: &str,
) -> OptionSession {
    use OptionSession::*;
    use chrono::Timelike;
    let Some(sessions) = option_windows(markets, root) else {
        return Unavailable;
    };
    if sessions.is_empty() {
        return Closed;
    }
    let close = sessions
        .iter()
        .filter_map(|session| {
            let start = session.start.with_timezone(&chrono_tz::America::New_York);
            let end = session.end.with_timezone(&chrono_tz::America::New_York);
            (start.date_naive() == date && end.date_naive() == date && end > start)
                .then_some((end.hour() * 60 + end.minute()) as u16)
        })
        .max();
    match close {
        Some(close) if close >= 16 * 60 => Open(None),
        Some(close) if (570..16 * 60).contains(&close) => {
            let pm_index = root_info(root)
                .is_some_and(|info| info.cash_settled && info.settlement == core::Settlement::Pm);
            Open(Some(if pm_index { close.min(13 * 60) } else { close }))
        }
        _ => Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A market with one regular session, `from` to `to` hours from `now`.
    fn session(now: chrono::DateTime<chrono::Utc>, from: i64, to: i64) -> serde_json::Value {
        let at = |hours| (now + chrono::TimeDelta::hours(hours)).to_rfc3339();
        serde_json::json!({"isOpen": true, "sessionHours": {
            "regularMarket": [{"start": at(from), "end": at(to)}]
        }})
    }

    /// A connected client of a fake Schwab at `base`.
    fn client(base: &str) -> broker::SchwabClient {
        let grant = serde_json::json!({
            "accessTokenIssued": chrono::Utc::now().to_rfc3339(),
            "tokenDictionary": {"accessToken": "fake-access", "expiresIn": 1800}
        });
        let store = broker::MemoryStore::new(
            Some(broker::TokenGrant::parse(&grant.to_string()).unwrap()),
            None,
            None,
        );
        broker::SchwabClient::with_config(
            std::sync::Arc::new(store),
            broker::ClientConfig {
                rest_base: base.parse().unwrap(),
                oauth_base: base.parse().unwrap(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn a_market_is_active_only_inside_a_regular_session() {
        let now = chrono::Utc::now();
        let markets: broker::Markets = serde_json::from_value(serde_json::json!({
            "equity": {"EQ": session(now, -1, 1)},
            "option": {"EQO": session(now, -2, -1), "IND": {"isOpen": true}}
        }))
        .unwrap();
        let expected = broker::MarketActivity {
            equities_open: true,
            ..Default::default()
        };
        assert_eq!(market_activity(&markets, now), expected);
        // The start is inside the session and the end is not.
        let start = now - chrono::TimeDelta::hours(2);
        assert!(market_activity(&markets, start).equity_options_open);
        let end = now - chrono::TimeDelta::hours(1);
        assert!(!market_activity(&markets, end).equity_options_open);
        assert_eq!(
            market_activity(&Default::default(), now),
            Default::default()
        );
    }

    #[tokio::test]
    async fn a_started_stream_is_told_which_markets_are_open() {
        let now = chrono::Utc::now();
        let hours = serde_json::json!({
            "equity": {"EQ": session(now, -1, 1)},
            "option": {"IND": session(now, -1, 1)}
        });
        // Anything else the streamer asks for is answered with 404.
        let app = axum::Router::new().route(
            "/marketdata/v1/markets",
            axum::routing::get(move || async move { Json(hours) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = client(&base);

        let mut cache = StreamCache::default();
        cache.collect(&client, true, &["SPY".to_owned()]);
        let stream = cache.handle.clone().unwrap();
        assert_eq!(stream.market_activity(), Default::default());
        let expected = broker::MarketActivity {
            equities_open: true,
            equity_options_open: false,
            index_options_open: true,
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while stream.market_activity() != expected {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the stream was never told the market hours");
        cache.retire().unwrap().shutdown().await;
    }

    #[tokio::test]
    async fn a_silent_delayed_feed_goes_stale() {
        use futures_util::{SinkExt, StreamExt};
        use serde_json::json;
        use tokio_tungstenite::tungstenite::Message;

        let streamer = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", streamer.local_addr().unwrap());
        // Acknowledges every command and quotes SPY once, delayed.
        tokio::spawn(async move {
            let (socket, _) = streamer.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            while let Some(Ok(message)) = socket.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                let frame: serde_json::Value = serde_json::from_str(&text).unwrap();
                let request = &frame["requests"][0];
                let mut replies = vec![json!({"response":[{
                    "service": request["service"], "command": request["command"],
                    "requestid": request["requestid"], "content": {"code": 0}
                }]})];
                if request["command"] == "SUBS" {
                    replies.push(json!({"data":[{"service":"LEVELONE_EQUITIES","content":[
                        {"key":"SPY","delayed":true,"1":10.0,"2":11.0}
                    ]}]}));
                }
                for reply in replies {
                    let reply = Message::Text(reply.to_string().into());
                    if socket.send(reply).await.is_err() {
                        return;
                    }
                }
            }
        });
        let preferences = json!({"streamerInfo":[{
            "streamerSocketUrl": url, "schwabClientCustomerId": "customer",
            "schwabClientCorrelId": "correlation", "schwabClientChannel": "channel",
            "schwabClientFunctionId": "function"
        }]});
        let app = axum::Router::new().route(
            "/trader/v1/userPreference",
            axum::routing::get(move || async move { Json(preferences) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut cache = StreamCache::default();
        cache.collect(&client(&base), true, &["SPY".to_owned()]);
        let quote = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(quote) = cache.snapshot("SPY") {
                    break quote;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("no quote arrived");
        assert_eq!(quote.feed, api::FeedStatus::Delayed);

        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::time::resume();
        let silent = cache.snapshot("SPY").unwrap();
        assert_eq!(silent.feed, api::FeedStatus::Stale);
        assert_eq!(silent.bid, quote.bid);
        cache.retire().unwrap().shutdown().await;
    }

    #[test]
    fn days_to_expiry_are_counted_on_the_eastern_calendar() {
        let date = |text: &str| text.parse::<NaiveDate>().unwrap();
        let at = |text: &str| {
            chrono::DateTime::parse_from_rfc3339(text)
                .unwrap()
                .timestamp_millis()
        };
        // Already the 25th in UTC, still the 24th in New York.
        let evening = at("2026-12-25T02:00:00Z");
        assert_eq!(eastern_date(evening), Some(date("2026-12-24")));
        assert_eq!(days_until(date("2026-12-25"), evening), Some(1));
        assert_eq!(days_until(date("2026-12-24"), evening), Some(0));
        assert_eq!(days_until(date("2026-12-23"), evening), None);
        // Daylight time begins on 2027-03-14: the offset moves from -5 to -4.
        for (instant, days) in [
            ("2027-03-14T04:59:59Z", 1),
            ("2027-03-14T05:00:00Z", 0),
            ("2027-03-15T03:59:59Z", 0),
        ] {
            assert_eq!(
                days_until(date("2027-03-14"), at(instant)),
                Some(days),
                "{instant}"
            );
        }
        assert_eq!(
            days_until(date("2027-03-14"), at("2027-03-15T04:00:00Z")),
            None
        );
    }
}
