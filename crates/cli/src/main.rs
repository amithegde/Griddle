mod args;
mod browser;
mod http;
mod output;

use std::{io::Write, process::ExitCode};

use args::{
    BatchCommand, Cli, Command, GroupCommand, JobCommand, OrderCommand, OrdersCommand,
    StrategyCommand, TelemetryCommand, TrackedPositionCommand,
};
use clap::{Parser, error::ErrorKind};
use griddle_api::{routes::*, telemetry_routes, *};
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
    /// The host's answer, when it says what was done all the same.
    result: Option<Box<serde_json::Value>>,
    /// Names the requests in the host's telemetry.
    trace_id: Option<String>,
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
            result: None,
            trace_id: None,
        }
    }

    fn input(message: impl Into<String>) -> Self {
        Self::new(2, "invalidInput", message)
    }

    fn config(message: &str) -> Self {
        Self::new(3, "configuration", message)
    }

    fn transport(message: impl Into<String>) -> Self {
        Self::new(4, "transport", message)
    }

    fn rejected(error: ApiError) -> Self {
        Self {
            exit: 5,
            code: FailureCode::Api(error.code),
            message: error.message,
            status: None,
            idempotency_key: None,
            result: None,
            trace_id: None,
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

    /// Adds the trace to read about this failure, unless nothing was sent.
    fn in_trace(mut self, trace_id: &str) -> Self {
        if !matches!(self.code, FailureCode::Local("invalidInput")) {
            self.trace_id = Some(trace_id.to_owned());
        }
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
        if let Some(result) = self.result {
            body["result"] = *result;
        }
        if let Some(trace_id) = self.trace_id {
            body["traceId"] = json!(trace_id);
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
        let host = Host::from_config(&cli.host)?.traced(cli.trace_id.clone());
        execute(&host, cli.command, cli.trace_id)
            .await
            .and_then(|report| report.write(cli.format))
            .map_err(|error| error.in_trace(host.trace_id()))
    }
    .await;
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => error.report(),
    }
}

async fn execute(
    host: &Host,
    command: Command,
    trace_id: Option<String>,
) -> Result<Report, Failure> {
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
                    market,
                    time_in_force,
                    mode,
                    role,
                    strategy_id,
                    position_id,
                } => {
                    let input = input.read()?;
                    let execution = if market {
                        Some(OrderExecution::Market)
                    } else {
                        input.execution
                    };
                    if matches!(execution, None | Some(OrderExecution::Limit))
                        && input.limit.is_none()
                    {
                        return Err(Failure::input(
                            "preview requires --limit-effect and --limit-price, --market, or an explicit JSON ticket",
                        ));
                    }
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
                        limit: input.limit,
                        execution,
                        stop_price: input.stop_price,
                        time_in_force,
                    };
                    let trade = TradeIntent {
                        mode: mode.into(),
                        role: role.map(Into::into),
                        strategy_id,
                        position_id,
                    };
                    host.post(ORDER_PREVIEW, &OrderPreviewRequest { ticket, trade })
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
        Command::Batch { command } => {
            let value = match command {
                BatchCommand::Analyze { input, position_id } => {
                    let tickets = input.read()?;
                    let symbol = tickets
                        .first()
                        .map(|ticket| ticket.symbol.clone())
                        .ok_or_else(|| Failure::input("a batch needs at least one ticket"))?;
                    let drafts = tickets
                        .into_iter()
                        .map(|ticket| PositionDraft {
                            legs: ticket.legs,
                            quantity: ticket.quantity,
                            limit: ticket.limit,
                        })
                        .collect();
                    if let Some(position_id) = position_id {
                        let request = AnalyzePositionRequest {
                            position_id,
                            view: None,
                            drafts,
                            iv_multiplier: None,
                            date_percent: None,
                            range_percent: None,
                            table: None,
                        };
                        host.post(ANALYZE_POSITION, &request).await?
                    } else {
                        let request = AnalyzeBatchRequest {
                            symbol,
                            drafts,
                            iv_multiplier: None,
                            date_percent: None,
                            range_percent: None,
                            table: None,
                        };
                        host.post(ANALYZE_BATCH, &request).await?
                    }
                }
                BatchCommand::Preview {
                    input,
                    mode,
                    strategy_id,
                    position_id,
                } => {
                    let request = BatchPreviewRequest {
                        tickets: input.read()?,
                        mode: mode.into(),
                        strategy_id,
                        position_id,
                    };
                    host.post(BATCH_PREVIEW, &request).await?
                }
                BatchCommand::Submit {
                    batch_id,
                    idempotency_key,
                } => {
                    let request = SubmitBatchRequest {
                        batch_id,
                        idempotency_key: idempotency_key
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                    };
                    host.submit_batch(&request).await?
                }
            };
            (value, None)
        }
        Command::Orders { command } => match command {
            OrdersCommand::Open => (host.get(OPEN_ORDERS, &EMPTY).await?, Some(Table::Orders)),
            OrdersCommand::Import { from, to } => (
                host.post(IMPORT_ORDERS, &ImportOrdersRequest { from, to })
                    .await?,
                None,
            ),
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
        Command::Telemetry { command } => telemetry(host, command, trace_id).await?,
        Command::Positions => (host.get(POSITIONS, &EMPTY).await?, Some(Table::Positions)),
        Command::Jobs { command } => {
            let value = match command.unwrap_or(JobCommand::List) {
                JobCommand::List => host.get(JOBS, &EMPTY).await?,
                JobCommand::History { job } => {
                    host.get(
                        JOB_HISTORY,
                        &JobHistoryRequest {
                            job: JobKey::Id(job),
                        },
                    )
                    .await?
                }
                JobCommand::Run { job } => {
                    host.post(
                        RUN_JOB,
                        &RunJobRequest {
                            job: JobKey::Id(job),
                        },
                    )
                    .await?
                }
                JobCommand::Rename { job, name } => {
                    host.post(
                        RENAME_JOB,
                        &RenameJobRequest {
                            job: JobKey::Id(job),
                            name,
                        },
                    )
                    .await?
                }
                JobCommand::Schedule {
                    job,
                    interval_seconds,
                    enabled,
                } => {
                    host.post(
                        JOB_SCHEDULE,
                        &JobScheduleRequest {
                            job: JobKey::Id(job),
                            interval_seconds,
                            enabled,
                        },
                    )
                    .await?
                }
            };
            (value, None)
        }
        Command::Strategies { command } => {
            let value = match command.unwrap_or(StrategyCommand::List) {
                StrategyCommand::List => host.get(STRATEGIES, &EMPTY).await?,
                StrategyCommand::Create { name } => {
                    host.post(
                        STRATEGIES,
                        &SaveStrategyRequest {
                            strategy_id: None,
                            name,
                        },
                    )
                    .await?
                }
                StrategyCommand::Rename { strategy_id, name } => {
                    host.post(
                        STRATEGIES,
                        &SaveStrategyRequest {
                            strategy_id: Some(strategy_id),
                            name,
                        },
                    )
                    .await?
                }
            };
            (value, None)
        }
        Command::TrackedPositions { command } => {
            let command = command.unwrap_or(TrackedPositionCommand::List);
            let table =
                matches!(command, TrackedPositionCommand::List).then_some(Table::TrackedPositions);
            let value = match command {
                TrackedPositionCommand::List => host.get(TRACKED_POSITIONS, &EMPTY).await?,
                TrackedPositionCommand::Show { position_id } => {
                    serde_json::to_value(tracked_position(host, &position_id).await?)
                        .map_err(|_| Failure::protocol("could not encode the position"))?
                }
                TrackedPositionCommand::Analyze {
                    position_id,
                    view,
                    legs,
                    quantity,
                    limit,
                    date_percent,
                    range_percent,
                    iv_multiplier,
                } => {
                    let limit = limit.read();
                    if legs.is_empty() && limit.is_some() {
                        return Err(Failure::input("a limit requires at least one --leg"));
                    }
                    if [date_percent, range_percent, iv_multiplier]
                        .into_iter()
                        .flatten()
                        .any(|value| !value.is_finite())
                    {
                        return Err(Failure::input("percents and multipliers must be finite"));
                    }
                    let request = AnalyzePositionRequest {
                        position_id,
                        view: view.map(Into::into),
                        drafts: if legs.is_empty() {
                            Vec::new()
                        } else {
                            vec![PositionDraft {
                                legs,
                                quantity: quantity.unwrap_or(1),
                                limit,
                            }]
                        },
                        iv_multiplier,
                        date_percent,
                        range_percent,
                        table: None,
                    };
                    host.post(ANALYZE_POSITION, &request).await?
                }
                TrackedPositionCommand::PreviewClose {
                    position_id,
                    order_id,
                    limit,
                    market,
                    time_in_force,
                } => {
                    let pricing = Pricing::read(limit, market, &time_in_force)?;
                    let position = tracked_position(host, &position_id).await?;
                    let mut orders = closing_orders(&position, order_id.as_deref())?;
                    if orders.len() > 1 {
                        if !pricing.market {
                            return Err(Failure::input(format!(
                                "closing this position takes {} orders, which cannot share one limit; use --market, close one order at a time with --order-id, or price each with batch",
                                orders.len()
                            )));
                        }
                        let request = BatchPreviewRequest {
                            tickets: orders
                                .into_iter()
                                .map(|legs| pricing.ticket(&position, legs))
                                .collect(),
                            mode: position.mode,
                            strategy_id: None,
                            position_id: Some(position.position_id),
                        };
                        host.post(BATCH_PREVIEW, &request).await?
                    } else {
                        let legs = orders.remove(0);
                        let request = pricing.request(position, OrderRole::Closing, legs);
                        host.post(ORDER_PREVIEW, &request).await?
                    }
                }
                TrackedPositionCommand::PreviewRoll {
                    position_id,
                    order_id,
                    date,
                    limit,
                    market,
                    time_in_force,
                } => {
                    let pricing = Pricing::read(limit, market, &time_in_force)?;
                    let position = tracked_position(host, &position_id).await?;
                    let request = RollPositionRequest {
                        position_id,
                        order_id,
                        date,
                    };
                    let roll: RollPositionResponse =
                        serde_json::from_value(host.post(ROLL_POSITION, &request).await?)
                            .map_err(|_| Failure::protocol("host returned an invalid roll"))?;
                    let legs = roll.legs.into_iter().map(|leg| leg.order).collect();
                    let request = pricing.request(position, OrderRole::Adjustment, legs);
                    host.post(ORDER_PREVIEW, &request).await?
                }
                TrackedPositionCommand::Prices {
                    position_id,
                    before,
                    limit,
                } => {
                    host.get(
                        POSITION_PRICE_HISTORY,
                        &PositionPriceHistoryRequest {
                            position_id,
                            before,
                            limit,
                        },
                    )
                    .await?
                }
                TrackedPositionCommand::Create {
                    name,
                    symbol,
                    mode,
                    strategy_id,
                } => {
                    host.post(
                        TRACKED_POSITIONS,
                        &CreateTrackedPositionRequest {
                            name,
                            symbol,
                            mode: mode.into(),
                            strategy_id,
                        },
                    )
                    .await?
                }
                TrackedPositionCommand::Assign {
                    position_id,
                    order_id,
                    role,
                } => {
                    host.post(
                        ASSIGN_ORDER,
                        &AssignOrderRequest {
                            position_id,
                            order_id,
                            role: role.map(Into::into),
                        },
                    )
                    .await?
                }
                TrackedPositionCommand::SetStrategy {
                    position_id,
                    strategy_id,
                } => {
                    host.post(
                        POSITION_STRATEGY,
                        &SavePositionStrategyRequest {
                            position_id,
                            strategy_id,
                        },
                    )
                    .await?
                }
            };
            (value, table)
        }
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

/// How an order built from a position's own legs is priced.
struct Pricing {
    limit: Option<OrderLimit>,
    market: bool,
    time_in_force: TimeInForce,
}

impl Pricing {
    fn read(limit: args::LimitInput, market: bool, time_in_force: &str) -> Result<Self, Failure> {
        let limit = limit.read();
        if limit.is_some() == market {
            return Err(Failure::input(
                "this order requires --limit-effect and --limit-price, or --market",
            ));
        }
        Ok(Self {
            limit,
            market,
            time_in_force: if time_in_force == "gtc" {
                TimeInForce::Gtc
            } else {
                TimeInForce::Day
            },
        })
    }

    fn ticket(&self, position: &TrackedPosition, legs: Vec<OrderLeg>) -> OrderTicket {
        OrderTicket {
            symbol: position.symbol.clone(),
            legs,
            // The host divides the contracts into strategy units.
            quantity: 1,
            limit: self.limit.clone(),
            execution: self.market.then_some(OrderExecution::Market),
            stop_price: None,
            time_in_force: self.time_in_force,
        }
    }

    fn request(
        self,
        position: TrackedPosition,
        role: OrderRole,
        legs: Vec<OrderLeg>,
    ) -> OrderPreviewRequest {
        OrderPreviewRequest {
            ticket: self.ticket(&position, legs),
            trade: TradeIntent {
                mode: position.mode,
                role: Some(role),
                strategy_id: None,
                position_id: Some(position.position_id),
            },
        }
    }
}

async fn tracked_position(host: &Host, id: &str) -> Result<TrackedPosition, Failure> {
    const EMPTY: [(&str, &str); 0] = [];
    let positions: Vec<TrackedPosition> =
        serde_json::from_value(host.get(TRACKED_POSITIONS, &EMPTY).await?)
            .map_err(|_| Failure::protocol("host returned invalid positions"))?;
    positions
        .into_iter()
        .find(|position| position.position_id == id)
        .ok_or_else(|| Failure::input("no position has that ID"))
}

/// The legs of the host's closing orders for a whole position, or of the one for
/// what one of its orders opened. Never empty.
fn closing_orders(
    position: &TrackedPosition,
    order_id: Option<&str>,
) -> Result<Vec<Vec<OrderLeg>>, Failure> {
    if position.contracts.is_none() {
        return Err(Failure::input(
            "the position's fills are incomplete, so what it holds is unknown",
        ));
    }
    let mut orders = match order_id {
        Some(id) => {
            let mut entries = position.orders.iter();
            let entry = entries
                .find(|entry| entry.order.order_id == id)
                .ok_or_else(|| Failure::input("the position has no order with that ID"))?;
            vec![entry.closing_legs.clone()]
        }
        None => position.closing_orders.clone(),
    };
    orders.retain(|legs| !legs.is_empty());
    if orders.is_empty() {
        return Err(Failure::input("nothing is held to close"));
    }
    Ok(orders)
}

async fn telemetry(
    host: &Host,
    command: TelemetryCommand,
    trace_id: Option<String>,
) -> Result<(serde_json::Value, Option<Table>), Failure> {
    const EMPTY: [(&str, &str); 0] = [];
    Ok(match command {
        TelemetryCommand::Status => (host.get(telemetry_routes::STATUS, &EMPTY).await?, None),
        TelemetryCommand::Logs {
            window,
            level,
            event,
            attribute,
            limit,
            before,
        } => {
            let (from, to) = window.bounds();
            let request = TelemetryLogsRequest {
                from,
                to,
                level,
                trace_id,
                event,
                attribute,
                before,
                limit,
            };
            (
                host.get(telemetry_routes::LOGS, &request).await?,
                Some(Table::Logs),
            )
        }
        TelemetryCommand::Traces {
            window,
            name,
            errors,
            min_ms,
            limit,
            before,
        } => {
            let (from, to) = window.bounds();
            let request = TelemetryTracesRequest {
                from,
                to,
                name,
                errors_only: errors.then_some(true),
                min_duration_ms: min_ms,
                before,
                limit,
            };
            (
                host.get(telemetry_routes::TRACES, &request).await?,
                Some(Table::Traces),
            )
        }
        TelemetryCommand::Trace { read } => {
            let request = TelemetryTraceRequest { trace_id: read };
            (host.get(telemetry_routes::TRACE, &request).await?, None)
        }
        TelemetryCommand::Metrics {
            name,
            window,
            points,
            limit,
        } => {
            let (from, to) = window.bounds();
            let request = TelemetryMetricsRequest {
                name,
                from,
                to,
                points: points.then_some(true),
                limit,
            };
            (
                host.get(telemetry_routes::METRICS, &request).await?,
                Some(Table::Series),
            )
        }
        TelemetryCommand::Level { level, minutes } => {
            let request = TelemetryLevelRequest { level, minutes };
            (host.post(telemetry_routes::LEVEL, &request).await?, None)
        }
    })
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
