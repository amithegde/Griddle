use std::io::Write;

use chrono::DateTime;
use chrono_tz::America::New_York;
use griddle_api::OptionChainResponse;
use serde_json::Value;

use crate::{Failure, args::Format};

pub struct Report {
    pub value: Value,
    pub table: Option<Table>,
}

impl Report {
    pub fn write(self, format: Format) -> Result<(), Failure> {
        let output = match (format, self.table) {
            (Format::Table, Some(table)) => table.render(&self.value)?,
            _ => format!("{}\n", self.value),
        };
        std::io::stdout()
            .lock()
            .write_all(output.as_bytes())
            .map_err(|_| {
                let mut error = Failure::new(8, "output", "could not write the command output");
                error.idempotency_key = self.value["idempotencyKey"].as_str().map(str::to_owned);
                error
            })
    }
}

pub enum Table {
    Expirations,
    Chain,
    Quotes,
    Orders,
    Positions,
    TrackedPositions,
    Groups,
    Logs,
    Traces,
    Series,
}

impl Table {
    fn render(self, value: &Value) -> Result<String, Failure> {
        let (list, columns): (_, &[&str]) = match self {
            Self::Expirations => (
                "expirations",
                &[
                    "/key/date",
                    "/key/root",
                    "/key/settlement",
                    "/settlementAt",
                    "/daysToExpiration",
                ],
            ),
            Self::Chain => (
                "contracts",
                &[
                    "/contract/symbol",
                    "/contract/strike",
                    "/contract/right",
                    "/quote/bid",
                    "/quote/ask",
                    "/quote/mark",
                    "/quote/delta",
                ],
            ),
            Self::Quotes => (
                "quotes",
                &[
                    "/symbol", "/bid", "/ask", "/last", "/mark", "/delta", "/theta", "/feed",
                ],
            ),
            Self::Orders => (
                "orders",
                &[
                    "/orderId",
                    "/ticket/symbol",
                    "/submissionState",
                    "/status",
                    "/ticket/quantity",
                    "/filledQuantity",
                    "/remainingQuantity",
                ],
            ),
            Self::Positions => (
                "positions",
                &[
                    "/positionId",
                    "/contract/symbol",
                    "/quantity",
                    "/averagePrice",
                    "/mark",
                    "/profitLossCents",
                ],
            ),
            // The response is the list itself.
            Self::TrackedPositions => (
                "",
                &[
                    "/positionId",
                    "/name",
                    "/symbol",
                    "/mode",
                    "/state",
                    "/summary/strategyType",
                    "/summary/units",
                    "/summary/entryDebitCents",
                    "/summary/exitCreditCents",
                    "/summary/valueCents",
                    "/summary/profitLossCents",
                    "/summary/daysToExpiration",
                    "/summary/openedAt",
                ],
            ),
            Self::Groups => (
                "groups",
                &[
                    "/groupId",
                    "/name",
                    "/symbol",
                    "/strategyType",
                    "/daysToExpiration",
                    "/netCostCents",
                    "/valueCents",
                    "/profitLossCents",
                ],
            ),
            Self::Logs => (
                "logs",
                &[
                    "/loggedAt",
                    "/level",
                    "/event",
                    "/body",
                    "/traceId",
                    "/attributes",
                ],
            ),
            Self::Traces => (
                "traces",
                &[
                    "/startedAt",
                    "/name",
                    "/status",
                    "/durationUs",
                    "/traceId",
                    "/attributes",
                ],
            ),
            Self::Series => (
                "series",
                &[
                    "/name",
                    "/unit",
                    "/count",
                    "/sum",
                    "/min",
                    "/max",
                    "/attributes",
                ],
            ),
        };
        // Events a moment apart are told apart.
        let time = match self {
            Self::Logs | Self::Traces => "%Y-%m-%d %H:%M:%S%.3f ET",
            _ => "%Y-%m-%d %H:%M ET",
        };
        let entries = if list.is_empty() { value } else { &value[list] }
            .as_array()
            .ok_or_else(|| Failure::protocol("host response is missing the requested list"))?;
        let mut output = columns
            .iter()
            .map(|path| path.rsplit('/').next().unwrap_or(path))
            .collect::<Vec<_>>()
            .join("\t");
        output.push('\n');
        for row in entries {
            let cells = columns
                .iter()
                .map(|path| match row.pointer(path) {
                    None | Some(Value::Null) => String::new(),
                    // Columns named `…At` hold UTC milliseconds; a table is read
                    // by a person, so it shows ET.
                    Some(value) if path.ends_with("At") => eastern(value, time),
                    Some(Value::String(text)) => text
                        .replace('\\', "\\\\")
                        .replace('\t', "\\t")
                        .replace('\r', "\\r")
                        .replace('\n', "\\n"),
                    Some(value) => value.to_string(),
                })
                .collect::<Vec<_>>();
            output.push_str(&cells.join("\t"));
            output.push('\n');
        }
        Ok(output)
    }
}

/// Anything that is not an instant is shown as it came.
fn eastern(value: &Value, format: &str) -> String {
    value
        .as_i64()
        .and_then(DateTime::from_timestamp_millis)
        .map_or_else(
            || value.to_string(),
            |time| time.with_timezone(&New_York).format(format).to_string(),
        )
}

pub fn nearest_strikes(value: Value, count: usize) -> Result<Value, Failure> {
    let mut chain: OptionChainResponse = serde_json::from_value(value)
        .map_err(|_| Failure::protocol("host returned an invalid option chain"))?;
    if !chain.contracts.is_empty() {
        let spot = chain
            .underlying_quote
            .as_ref()
            .and_then(|quote| quote.mark.or(quote.last))
            .ok_or_else(|| {
                Failure::protocol(
                    "cannot narrow strikes because the underlying quote has no mark or last price",
                )
            })?;
        let mut strikes: Vec<_> = chain
            .contracts
            .iter()
            .map(|entry| entry.contract.strike)
            .collect();
        strikes.sort_unstable_by_key(|strike| (strike.abs_diff(spot), *strike));
        strikes.dedup();
        strikes.truncate(count);
        strikes.sort_unstable();
        chain
            .contracts
            .retain(|entry| strikes.binary_search(&entry.contract.strike).is_ok());
    }
    serde_json::to_value(chain).map_err(|_| Failure::protocol("could not encode the option chain"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_table_shows_instants_in_eastern_time() {
        // 2027-03-13 21:00 ET is already the 14th in UTC; the 14th begins
        // daylight time, so its 16:00 is 20:00 UTC rather than 21:00.
        let value = json!({"expirations": [
            {"settlementAt": 1_804_989_600_000_i64},
            {"settlementAt": 1_805_054_400_000_i64},
            {"settlementAt": null},
        ]});
        let table = Table::Expirations.render(&value).ok().unwrap();
        let times: Vec<_> = table
            .lines()
            .skip(1)
            .map(|line| line.split('\t').nth(3).unwrap())
            .collect();
        assert_eq!(times, ["2027-03-13 21:00 ET", "2027-03-14 16:00 ET", ""]);
    }
}
