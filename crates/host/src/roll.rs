//! The legs that roll what a position holds into a later expiration.

use axum::{Json, extract::State};
use griddle_api as api;

use crate::{Body, Failure, Host, Params, Result, market, trades};

/// The legs behind `order_id`, or everything held, with their contracts.
fn held(position: &api::TrackedPosition, order_id: Option<&str>) -> Result<Vec<api::ContractLeg>> {
    let contracts = position
        .contracts
        .as_ref()
        .ok_or_else(|| Failure::conflict("Position fills are incomplete"))?;
    let legs: Vec<_> = match order_id {
        Some(id) => position
            .orders
            .iter()
            .find(|entry| entry.order.order_id == id)
            .ok_or_else(|| Failure::missing("The position has no order with that ID"))?
            .closing_legs
            .clone(),
        None => contracts
            .iter()
            .filter_map(|contract| contract.closing_leg.clone())
            .collect(),
    };
    if legs.is_empty() {
        return Err(Failure::invalid("Nothing is held to roll"));
    }
    // Each leg is closed and opened again, and an order holds four.
    if legs.len() > 2 {
        return Err(Failure::invalid("One order can roll up to two legs"));
    }
    let legs: Vec<_> = legs
        .into_iter()
        .map(|order| {
            let contract = contracts
                .iter()
                .find(|contract| contract.symbol == order.symbol)
                .and_then(|contract| contract.contract.clone())
                .ok_or_else(Failure::internal)?;
            Ok(api::ContractLeg { contract, order })
        })
        .collect::<Result<_>>()?;
    // Rolled together they would become one contract, bought and sold.
    if let [first, second] = legs.as_slice()
        && first.contract.strike == second.contract.strike
        && first.contract.right == second.contract.right
    {
        return Err(Failure::invalid(
            "These legs would become the same contract. Roll each in an order of its own.",
        ));
    }
    Ok(legs)
}

/// The listed expiration to roll into: later than every held one and of their
/// series, so that a PM contract never becomes an AM one. The nearest, unless
/// `date` asks for another.
fn target<'a>(
    listed: &'a [api::Expiration],
    held: &[api::ContractLeg],
    date: Option<&str>,
) -> Result<&'a api::Expiration> {
    let keys = || held.iter().map(|leg| &leg.contract.expiration.key);
    let last = keys()
        .max_by(|a, b| a.date.cmp(&b.date))
        .ok_or_else(Failure::internal)?;
    let same_series =
        |key: &api::ExpirationKey| key.root == last.root && key.settlement == last.settlement;
    if !keys().all(same_series) {
        return Err(Failure::invalid(
            "Roll contracts of different option series in separate orders",
        ));
    }
    listed
        .iter()
        .filter(|item| same_series(&item.key) && item.key.date > last.date)
        .filter(|item| date.is_none_or(|date| item.key.date == date))
        .min_by(|a, b| a.key.date.cmp(&b.key.date))
        .ok_or_else(|| {
            Failure::invalid("No later expiration of the same option series is listed there")
        })
}

fn opposite(instruction: api::Instruction) -> api::Instruction {
    use api::Instruction::{BuyToClose, BuyToOpen, SellToClose, SellToOpen};
    match instruction {
        SellToClose => BuyToOpen,
        BuyToClose => SellToOpen,
        BuyToOpen => SellToClose,
        SellToOpen => BuyToClose,
    }
}

pub(crate) async fn roll(
    State(host): State<Host>,
    Body(request): Body<api::RollPositionRequest>,
) -> Result<Json<api::RollPositionResponse>> {
    let position = host
        .0
        .db
        .read(|db| trades::position(db, &request.position_id))?;
    let mut legs = held(&position, request.order_id.as_deref())?;
    let symbol = position.symbol;
    let listed = market::expirations(
        State(host.clone()),
        Params(api::ExpirationsRequest {
            symbol: symbol.clone(),
        }),
    )
    .await?;
    let expiration = target(&listed.expirations, &legs, request.date.as_deref())?.clone();
    let chain = market::chain(
        State(host),
        Params(api::OptionChainRequest {
            symbol,
            expiration: expiration.key.clone(),
        }),
    )
    .await?;
    let opening = legs
        .iter()
        .map(|leg| {
            let contract = chain
                .contracts
                .iter()
                .map(|entry| &entry.contract)
                .find(|contract| {
                    contract.strike == leg.contract.strike && contract.right == leg.contract.right
                })
                .ok_or_else(|| {
                    Failure::invalid("That expiration does not list every strike to roll")
                })?;
            Ok(api::ContractLeg {
                order: api::OrderLeg {
                    symbol: contract.symbol.clone(),
                    quantity: leg.order.quantity,
                    instruction: opposite(leg.order.instruction),
                },
                contract: contract.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    legs.extend(opening);
    Ok(Json(api::RollPositionResponse { expiration, legs }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leg(symbol: &str) -> api::ContractLeg {
        api::ContractLeg {
            contract: market::contract(symbol, None, None).unwrap(),
            order: api::OrderLeg {
                symbol: symbol.into(),
                quantity: 1,
                instruction: api::Instruction::SellToClose,
            },
        }
    }

    #[test]
    fn a_roll_stays_in_its_option_series() {
        // An AM contract is listed first on the third Friday.
        let listed: Vec<_> = [
            "SPXW  300118C05000000",
            "SPX   300215C05000000",
            "SPXW  300215C05000000",
            "SPXW  300222C05000000",
        ]
        .map(|symbol| leg(symbol).contract.expiration)
        .into();
        let held = [leg("SPXW  300111C05000000"), leg("SPXW  300118C05100000")];
        let found = |date| {
            target(&listed, &held, date).map(|item| (item.key.root.clone(), item.key.date.clone()))
        };
        assert_eq!(found(None).ok(), Some(("SPXW".into(), "2030-02-15".into())));
        assert_eq!(
            found(Some("2030-02-22")).ok(),
            Some(("SPXW".into(), "2030-02-22".into()))
        );
        // Neither the expiration held last nor one that is not listed.
        assert!(found(Some("2030-01-18")).is_err());
        assert!(found(Some("2030-02-16")).is_err());
        let mixed = [leg("SPXW  300118C05000000"), leg("SPX   300118C05000000")];
        assert!(target(&listed, &mixed, None).is_err());
    }
}
