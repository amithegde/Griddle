mod args;
mod browser;
mod http;
mod output;

use std::{io::Write, process::ExitCode};

use args::{Cli, Command, GroupCommand, OrderCommand, OrdersCommand};
use clap::{Parser, error::ErrorKind};
use griddle_api::{routes::*, *};
use http::Host;
use output::{Report, Table};
use reqwest::StatusCode;
use serde::Serialize;
use serde_json::json;

#[derive(Debug)]
struct Failure {
    exit: u8,
    code: FailureCode,
    message: String,
    status: Option<u16>,
    idempotency_key: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum FailureCode {
    Local(&'static str),
    Api(ErrorCode),
}

impl Failure {
    fn new(exit: u8, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            exit,
            code: FailureCode::Local(code),
            message: message.into(),
            status: None,
            idempotency_key: None,
        }
    }

    fn input(message: impl Into<String>) -> Self {
        Self::new(2, "invalidInput", message)
    }

    fn config(message: &str) -> Self {
        Self::new(3, "configuration", message)
    }

    fn transport(message: &str) -> Self {
        Self::new(4, "transport", message)
    }

    fn rejected(error: ApiError) -> Self {
        Self {
            exit: 5,
            code: FailureCode::Api(error.code),
            message: error.message,
            status: None,
            idempotency_key: None,
        }
    }

    fn protocol(message: &str) -> Self {
        Self::new(6, "protocol", message)
    }

    fn unknown() -> Self {
        Self::new(
            7,
            "submissionUnknown",
            "Submit outcome is unknown. Before retrying with the same idempotency key, check orders open and orders history.",
        )
    }

    fn cancellation_unknown() -> Self {
        Self::new(
            7,
            "cancellationUnknown",
            "Cancel outcome is unknown. Check orders open and orders history.",
        )
    }

    fn with_status(mut self, status: StatusCode) -> Self {
        self.status = Some(status.as_u16());
        self
    }

    fn report(self) -> ExitCode {
        let mut body = json!({ "code": self.code, "message": self.message });
        if let Some(status) = self.status {
            body["status"] = json!(status);
        }
        if let Some(key) = self.idempotency_key {
            body["idempotencyKey"] = json!(key);
        }
        let _ = writeln!(std::io::stderr().lock(), "{body}");
        self.exit.into()
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => return Failure::input(error.to_string()).report(),
    };
    let result = async {
        let host = Host::from_config(&cli.host)?;
        let report = execute(&host, cli.command).await?;
        report.write(cli.format)
    }
    .await;
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => error.report(),
    }
}

async fn execute(host: &Host, command: Command) -> Result<Report, Failure> {
    const EMPTY: [(&str, &str); 0] = [];
    let (value, table) = match command {
        Command::Health => (host.get(HEALTH, &EMPTY).await?, None),
        Command::Open { print_url } => (open(host, print_url).await?, None),
        Command::Expirations { symbol } => (
            host.get(EXPIRATIONS, &ExpirationsRequest { symbol })
                .await?,
            Some(Table::Expirations),
        ),
        Command::Chain {
            symbol,
            date,
            root,
            settlement,
            near,
        } => {
            let request = OptionChainRequest {
                symbol,
                expiration: ExpirationKey {
                    date,
                    root,
                    settlement: args::settlement(&settlement),
                },
            };
            let mut value = host.get(OPTION_CHAIN, &request).await?;
            if let Some(near) = near {
                value = output::nearest_strikes(value, near as usize)?;
            }
            (value, Some(Table::Chain))
        }
        Command::Quotes { symbols } => (
            host.get(
                QUOTES,
                &QuotesRequest {
                    symbols: symbols.join(","),
                },
            )
            .await?,
            Some(Table::Quotes),
        ),
        Command::Analyze {
            input,
            valuation_at,
            iv_multiplier,
            spot_low,
            spot_high,
        } => {
            if iv_multiplier.is_some_and(|value| !value.is_finite()) {
                return Err(Failure::input("--iv-multiplier must be finite"));
            }
            let input = input.read()?;
            let request = AnalyzeRequest {
                symbol: input.symbol,
                legs: input.legs,
                quantity: input.quantity,
                limit: input.limit,
                valuation_at,
                iv_multiplier,
                range: spot_low
                    .zip(spot_high)
                    .map(|(low, high)| SpotRange { low, high }),
                date_percent: None,
                range_percent: None,
                table: None,
            };
            (host.post(ANALYZE, &request).await?, None)
        }
        Command::Order { command } => {
            let value = match command {
                OrderCommand::Preview {
                    input,
                    time_in_force,
                } => {
                    let input = input.read()?;
                    let time_in_force =
                        input
                            .time_in_force
                            .unwrap_or(match time_in_force.as_deref() {
                                Some("gtc") => TimeInForce::Gtc,
                                _ => TimeInForce::Day,
                            });
                    let ticket = OrderTicket {
                        symbol: input.symbol,
                        legs: input.legs,
                        quantity: input.quantity,
                        limit: input.limit.ok_or_else(|| Failure::input("preview requires --limit-effect and --limit-price or a JSON ticket"))?,
                        time_in_force,
                    };
                    host.post(ORDER_PREVIEW, &OrderPreviewRequest { ticket })
                        .await?
                }
                OrderCommand::Submit {
                    preview_id,
                    idempotency_key,
                } => {
                    let request = SubmitOrderRequest {
                        preview_id,
                        idempotency_key: idempotency_key
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                    };
                    host.submit(&request).await?
                }
                OrderCommand::Cancel { order_id } => {
                    host.cancel(&CancelOrderRequest { order_id }).await?
                }
            };
            (value, None)
        }
        Command::Orders { command } => match command {
            OrdersCommand::Open => (host.get(OPEN_ORDERS, &EMPTY).await?, Some(Table::Orders)),
            OrdersCommand::History {
                from_entered_at,
                to_entered_at,
                limit,
            } => (
                host.get(
                    ORDER_HISTORY,
                    &OrderHistoryRequest {
                        from_entered_at,
                        to_entered_at,
                        limit,
                    },
                )
                .await?,
                Some(Table::Orders),
            ),
        },
        Command::Positions => (host.get(POSITIONS, &EMPTY).await?, Some(Table::Positions)),
        Command::StrategyGroups { command } => match command.unwrap_or(GroupCommand::List) {
            GroupCommand::List => (
                host.get(STRATEGY_GROUPS, &EMPTY).await?,
                Some(Table::Groups),
            ),
            GroupCommand::Create { name, position_ids } => (
                host.post(
                    STRATEGY_GROUPS,
                    &CreateStrategyGroupRequest { name, position_ids },
                )
                .await?,
                None,
            ),
            GroupCommand::Rename { group_id, name } => (
                host.post(
                    RENAME_STRATEGY_GROUP,
                    &RenameStrategyGroupRequest { group_id, name },
                )
                .await?,
                None,
            ),
            GroupCommand::Ungroup { group_id } => (
                host.post(UNGROUP_STRATEGY, &UngroupStrategyRequest { group_id })
                    .await?,
                None,
            ),
        },
    };
    Ok(Report { value, table })
}

async fn open(host: &Host, print_url: bool) -> Result<serde_json::Value, Failure> {
    let value = host.post(LOGIN_CODE, &json!({})).await?;
    let response: LoginCodeResponse = serde_json::from_value(value)
        .map_err(|_| Failure::protocol("host returned an invalid login response"))?;
    let code = response.code.expose();
    if !code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err(Failure::protocol("host returned an invalid login code"));
    }
    let url = host.web_url(code);
    if print_url {
        return Ok(json!({ "url": url }));
    }
    browser::open(&url)
        .map_err(|_| Failure::config("could not open a browser; use griddle open --print-url"))?;
    Ok(json!({ "opened": true }))
}
