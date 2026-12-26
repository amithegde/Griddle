use std::{io, path::PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum};
use griddle_api::{
    DEFAULT_HOST_ADDR, Instruction, OrderExecution, OrderLeg, OrderLimit, OrderTicket, Price,
    PriceEffect, Settlement, TelemetryLevel, TimeInForce, UnixMillis,
};

use crate::Failure;

#[derive(Parser)]
#[command(about = "Drive the local Griddle host", version)]
pub struct Cli {
    /// Numeric loopback address and port, for example 127.0.0.1:17345.
    #[arg(long, global = true, default_value = DEFAULT_HOST_ADDR)]
    pub host: String,
    /// Use compact TSV for list commands.
    #[arg(long, global = true, value_enum, default_value_t = Format::Json)]
    pub format: Format,
    /// Trace ID this command's requests carry, to group several commands;
    /// 32 hex digits, a new one otherwise. `telemetry logs` also filters by it.
    #[arg(long, global = true, value_parser = parse_trace_id)]
    pub trace_id: Option<String>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Format {
    Json,
    Table,
}

#[derive(Subcommand)]
pub enum Command {
    Health,
    /// Open the web app of the running host in the default browser.
    Open {
        /// Print the single-use login URL instead of opening it.
        #[arg(long)]
        print_url: bool,
    },
    Expirations {
        symbol: String,
    },
    Chain {
        symbol: String,
        #[arg(long)]
        date: String,
        #[arg(long)]
        root: String,
        #[arg(long, value_parser = ["am", "pm"])]
        settlement: String,
        /// Return the N nearest distinct strikes to the underlying mark or last.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        near: Option<u32>,
    },
    Quotes {
        #[arg(required = true, num_args = 1..)]
        symbols: Vec<String>,
    },
    Analyze {
        #[command(flatten)]
        input: TicketInput,
        /// Projected valuation time in Unix milliseconds.
        #[arg(long, allow_negative_numbers = true)]
        valuation_at: Option<UnixMillis>,
        #[arg(long)]
        iv_multiplier: Option<f64>,
        /// Lower end of the spot range in fixed-point API units.
        #[arg(long, requires = "spot_high", allow_negative_numbers = true)]
        spot_low: Option<Price>,
        /// Upper end of the spot range in fixed-point API units.
        #[arg(long, requires = "spot_low", allow_negative_numbers = true)]
        spot_high: Option<Price>,
    },
    Order {
        #[command(subcommand)]
        command: OrderCommand,
    },
    /// Review and send several orders as one trade, up to eight of four legs each.
    Batch {
        #[command(subcommand)]
        command: BatchCommand,
    },
    Orders {
        #[command(subcommand)]
        command: OrdersCommand,
    },
    Positions,
    /// Manage locally tracked live and paper positions.
    TrackedPositions {
        #[command(subcommand)]
        command: Option<TrackedPositionCommand>,
    },
    /// Manage durable strategy names.
    Strategies {
        #[command(subcommand)]
        command: Option<StrategyCommand>,
    },
    Jobs {
        #[command(subcommand)]
        command: Option<JobCommand>,
    },
    StrategyGroups {
        #[command(subcommand)]
        command: Option<GroupCommand>,
    },
    /// Read what the host recorded about itself: logs, traces and metrics.
    Telemetry {
        #[command(subcommand)]
        command: TelemetryCommand,
    },
}

#[derive(Subcommand)]
pub enum TelemetryCommand {
    /// The level, the size, what was lost and the latest host runs.
    Status,
    /// Events, newest first; the last hour unless a window or --trace-id is given.
    Logs {
        #[command(flatten)]
        window: Window,
        /// This level and what is more severe.
        #[arg(long, value_parser = parse_level)]
        level: Option<TelemetryLevel>,
        #[arg(long)]
        event: Option<String>,
        /// KEY=VALUE, for a recorded attribute such as griddle.order.id.
        #[arg(long)]
        attribute: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
        /// Only rows before this ID, to read further back.
        #[arg(long)]
        before: Option<i64>,
    },
    /// The first span of each stored trace, newest first.
    Traces {
        #[command(flatten)]
        window: Window,
        /// Part of the span name.
        #[arg(long)]
        name: Option<String>,
        /// Only traces that hold an error.
        #[arg(long)]
        errors: bool,
        #[arg(long)]
        min_ms: Option<u64>,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long)]
        before: Option<i64>,
    },
    /// Every span and log of one trace.
    Trace {
        // Its own name: `trace_id` is the global option.
        #[arg(value_name = "TRACE_ID", value_parser = parse_trace_id)]
        read: String,
    },
    /// Totals per series.
    Metrics {
        name: Option<String>,
        #[command(flatten)]
        window: Window,
        /// Include each export interval.
        #[arg(long)]
        points: bool,
        /// The most points, the newest kept: 1 to 1000, 100 unless given.
        #[arg(long, requires = "points")]
        limit: Option<u32>,
    },
    /// Store another level for a while.
    Level {
        #[arg(value_parser = parse_level)]
        level: TelemetryLevel,
        /// 1 to 240; 15 unless given.
        #[arg(long)]
        minutes: Option<u32>,
    },
}

/// The time read: the last hour unless given.
#[derive(Args)]
pub struct Window {
    /// How far back, such as 30m, 4h or 2d.
    #[arg(long, value_parser = parse_since, conflicts_with_all = ["from", "to"])]
    since: Option<i64>,
    /// Lower bound in Unix milliseconds.
    #[arg(long, allow_negative_numbers = true)]
    from: Option<UnixMillis>,
    /// Upper bound in Unix milliseconds.
    #[arg(long, allow_negative_numbers = true)]
    to: Option<UnixMillis>,
}

impl Window {
    /// The lower and upper bound asked for.
    pub fn bounds(self) -> (Option<UnixMillis>, Option<UnixMillis>) {
        let since = self
            .since
            .map(|since| chrono::Utc::now().timestamp_millis() - since);
        (since.or(self.from), self.to)
    }
}

/// A duration in milliseconds.
fn parse_since(value: &str) -> Result<i64, String> {
    [
        ("s", 1_000),
        ("m", 60_000),
        ("h", 3_600_000),
        ("d", 86_400_000),
    ]
    .iter()
    .find_map(|(unit, millis)| {
        let count: u32 = value.strip_suffix(unit)?.parse().ok()?;
        Some(i64::from(count) * millis)
    })
    .ok_or_else(|| "expected a whole number followed by s, m, h or d".into())
}

fn parse_level(value: &str) -> Result<TelemetryLevel, String> {
    match value {
        "verbose" => Ok(TelemetryLevel::Verbose),
        "status" => Ok(TelemetryLevel::Status),
        "warning" => Ok(TelemetryLevel::Warning),
        "error" => Ok(TelemetryLevel::Error),
        _ => Err("level must be verbose, status, warning or error".into()),
    }
}

/// A W3C trace ID, which is not all zeros.
fn parse_trace_id(value: &str) -> Result<String, String> {
    let valid = value.len() == 32
        && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        && value.bytes().any(|byte| byte != b'0');
    if valid {
        Ok(value.to_ascii_lowercase())
    } else {
        Err("a trace ID is 32 hex digits, not all zeros".into())
    }
}

#[derive(Subcommand)]
pub enum OrderCommand {
    Preview {
        #[command(flatten)]
        input: TicketInput,
        /// Request a Day market order with no limit price.
        #[arg(long, conflicts_with_all = ["ticket", "limit_effect", "limit_price"])]
        market: bool,
        /// Defaults to day with flags.
        #[arg(long, value_parser = ["day", "gtc"], conflicts_with = "ticket")]
        time_in_force: Option<String>,
        #[arg(long, value_enum, default_value = "paper")]
        mode: Mode,
        #[arg(long, value_enum)]
        role: Option<Role>,
        #[arg(long)]
        strategy_id: Option<String>,
        #[arg(long)]
        position_id: Option<String>,
    },
    Submit {
        #[arg(long)]
        preview_id: String,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
    Cancel {
        #[arg(long)]
        order_id: String,
    },
}

#[derive(Subcommand)]
pub enum BatchCommand {
    /// Value the payoff of all the orders together.
    Analyze {
        #[command(flatten)]
        input: TicketsInput,
        /// Value them with what this position holds.
        #[arg(long)]
        position_id: Option<String>,
    },
    /// Preview the orders. They are sent in the order given.
    Preview {
        #[command(flatten)]
        input: TicketsInput,
        #[arg(long, value_enum, default_value = "paper")]
        mode: Mode,
        #[arg(long)]
        strategy_id: Option<String>,
        /// Submitting creates a position without this.
        #[arg(long)]
        position_id: Option<String>,
    },
    /// Send a previewed batch. Live sending stops at the first order that Schwab
    /// does not accept.
    Submit {
        #[arg(long)]
        batch_id: String,
        #[arg(long)]
        idempotency_key: Option<String>,
    },
}

#[derive(Args)]
pub struct TicketsInput {
    /// Read a JSON array of OrderTicket objects from a file or from stdin with '-'.
    #[arg(long)]
    tickets: PathBuf,
}

impl TicketsInput {
    pub fn read(self) -> Result<Vec<OrderTicket>, Failure> {
        serde_json::from_slice(&read_input(&self.tickets, "could not read the tickets")?)
            .map_err(|_| Failure::input("the tickets are not a JSON array of order tickets"))
    }
}

/// A file's bytes, or those of stdin for '-'.
fn read_input(path: &std::path::Path, failure: &'static str) -> Result<Vec<u8>, Failure> {
    if path.as_os_str() == "-" {
        io::read_to_string(io::stdin()).map(String::into_bytes)
    } else {
        std::fs::read(path)
    }
    .map_err(|_| Failure::input(failure))
}

#[derive(Subcommand)]
pub enum OrdersCommand {
    Open,
    /// Import orders entered in Schwab or thinkorswim using inclusive ET dates.
    Import {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: Option<String>,
    },
    History {
        /// Lower bound in Unix milliseconds.
        #[arg(long, allow_negative_numbers = true)]
        from_entered_at: Option<UnixMillis>,
        /// Upper bound in Unix milliseconds.
        #[arg(long, allow_negative_numbers = true)]
        to_entered_at: Option<UnixMillis>,
        #[arg(long)]
        limit: Option<u32>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Mode {
    Paper,
    Live,
}

impl From<Mode> for griddle_api::TradeMode {
    fn from(value: Mode) -> Self {
        match value {
            Mode::Paper => Self::Paper,
            Mode::Live => Self::Live,
        }
    }
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Role {
    Opening,
    Adjustment,
    Closing,
}

impl From<Role> for griddle_api::OrderRole {
    fn from(value: Role) -> Self {
        match value {
            Role::Opening => Self::Opening,
            Role::Adjustment => Self::Adjustment,
            Role::Closing => Self::Closing,
        }
    }
}

#[derive(Subcommand)]
pub enum StrategyCommand {
    List,
    Create {
        #[arg(long)]
        name: String,
    },
    Rename {
        #[arg(long)]
        strategy_id: String,
        #[arg(long)]
        name: String,
    },
}

#[derive(Subcommand)]
pub enum JobCommand {
    List,
    History {
        #[arg(long)]
        job: String,
    },
    Run {
        #[arg(long)]
        job: String,
    },
    Rename {
        #[arg(long)]
        job: String,
        #[arg(long)]
        name: String,
    },
    Schedule {
        #[arg(long)]
        job: String,
        #[arg(long)]
        interval_seconds: Option<u32>,
        #[arg(long)]
        enabled: Option<bool>,
    },
}

#[derive(Subcommand)]
pub enum TrackedPositionCommand {
    List,
    /// One position with its orders, results and closing legs.
    Show {
        #[arg(long)]
        position_id: String,
    },
    /// Value a position's payoffs, with or without the legs of a new order.
    Analyze {
        #[arg(long)]
        position_id: String,
        /// The host chooses one when this is omitted or unavailable.
        #[arg(long, value_enum)]
        view: Option<View>,
        /// A leg of a new order. Repeat for each. Format is INSTRUCTION,QUANTITY,SYMBOL.
        #[arg(long = "leg", value_parser = parse_leg)]
        legs: Vec<OrderLeg>,
        /// Strategy units of the new order. Defaults to 1.
        #[arg(long, requires = "legs")]
        quantity: Option<u32>,
        #[command(flatten)]
        limit: LimitInput,
        /// Projected date from now (0) to the front expiration (100).
        #[arg(long)]
        date_percent: Option<f64>,
        /// Percent either side of spot.
        #[arg(long)]
        range_percent: Option<f64>,
        #[arg(long)]
        iv_multiplier: Option<f64>,
    },
    /// Preview the order that closes what the position holds. Submit it with
    /// `order submit`. More than four contracts take several orders, previewed
    /// with --market as a batch for `batch submit`.
    PreviewClose {
        #[arg(long)]
        position_id: String,
        /// Close only what is still held of this order's opening legs.
        #[arg(long)]
        order_id: Option<String>,
        #[command(flatten)]
        limit: LimitInput,
        /// Request a Day market order with no limit price.
        #[arg(long, conflicts_with_all = ["limit_effect", "limit_price"])]
        market: bool,
        #[arg(long, value_parser = ["day", "gtc"], default_value = "day")]
        time_in_force: String,
    },
    /// Preview the order that closes what is held and opens the same strikes at a
    /// later expiration of the same option series.
    PreviewRoll {
        #[arg(long)]
        position_id: String,
        /// Roll only what is still held of this order.
        #[arg(long)]
        order_id: Option<String>,
        /// Expiration to roll into, YYYY-MM-DD. Defaults to the next one listed.
        #[arg(long)]
        date: Option<String>,
        #[command(flatten)]
        limit: LimitInput,
        /// Request a Day market order with no limit price.
        #[arg(long, conflicts_with_all = ["limit_effect", "limit_price"])]
        market: bool,
        #[arg(long, value_parser = ["day", "gtc"], default_value = "day")]
        time_in_force: String,
    },
    /// Read recorded option leg prices, newest first.
    Prices {
        #[arg(long)]
        position_id: String,
        /// The nextBefore UTC millisecond value from an earlier page.
        #[arg(long, allow_hyphen_values = true)]
        before: Option<i64>,
        #[arg(long)]
        limit: Option<u32>,
    },
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        symbol: String,
        #[arg(long, value_enum, default_value = "paper")]
        mode: Mode,
        #[arg(long)]
        strategy_id: Option<String>,
    },
    Assign {
        #[arg(long)]
        position_id: String,
        #[arg(long)]
        order_id: String,
        #[arg(long, value_enum)]
        role: Option<Role>,
    },
    SetStrategy {
        #[arg(long)]
        position_id: String,
        /// Omit to clear the current strategy.
        #[arg(long)]
        strategy_id: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum GroupCommand {
    List,
    Create {
        #[arg(long)]
        name: String,
        #[arg(long = "position-id", required = true)]
        position_ids: Vec<String>,
    },
    Rename {
        #[arg(long)]
        group_id: String,
        #[arg(long)]
        name: String,
    },
    Ungroup {
        #[arg(long)]
        group_id: String,
    },
}

#[derive(Args)]
pub struct TicketInput {
    /// Read an OrderTicket JSON object from a file or from stdin with '-'.
    #[arg(long, conflicts_with_all = ["symbol", "legs", "quantity", "limit_effect", "limit_price"])]
    ticket: Option<PathBuf>,
    #[arg(long, required_unless_present = "ticket")]
    symbol: Option<String>,
    /// Repeat for each leg. Format is INSTRUCTION,QUANTITY,SYMBOL.
    #[arg(long = "leg", value_parser = parse_leg, required_unless_present = "ticket")]
    legs: Vec<OrderLeg>,
    /// Number of strategy units. Defaults to 1 with flags.
    #[arg(long)]
    quantity: Option<u32>,
    #[command(flatten)]
    limit: LimitInput,
}

#[derive(Args)]
pub struct LimitInput {
    #[arg(long, requires = "limit_price", value_parser = ["debit", "credit", "even"])]
    limit_effect: Option<String>,
    /// Limit per strategy unit in fixed-point API units.
    #[arg(long, requires = "limit_effect", allow_negative_numbers = true)]
    limit_price: Option<Price>,
}

impl LimitInput {
    pub fn read(self) -> Option<OrderLimit> {
        self.limit_effect
            .zip(self.limit_price)
            .map(|(effect, price)| OrderLimit {
                effect: match effect.as_str() {
                    "debit" => PriceEffect::Debit,
                    "credit" => PriceEffect::Credit,
                    _ => PriceEffect::Even,
                },
                price,
            })
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum View {
    /// What the position holds now.
    Current,
    /// What its opening and adjustment orders built.
    Entry,
    /// Its closing orders on their own.
    Closing,
    /// The new order on its own.
    Order,
    /// The position once the new order fills.
    Combined,
}

impl From<View> for griddle_api::PositionView {
    fn from(value: View) -> Self {
        match value {
            View::Current => Self::Current,
            View::Entry => Self::Entry,
            View::Closing => Self::Closing,
            View::Order => Self::Order,
            View::Combined => Self::Combined,
        }
    }
}

impl TicketInput {
    pub fn read(self) -> Result<TicketParts, Failure> {
        if let Some(path) = self.ticket {
            let bytes = read_input(&path, "could not read the ticket")?;
            let ticket: OrderTicket = serde_json::from_slice(&bytes)
                .map_err(|err| Failure::input(format!("invalid ticket JSON: {err}")))?;
            return Ok(TicketParts {
                symbol: ticket.symbol,
                legs: ticket.legs,
                quantity: ticket.quantity,
                limit: ticket.limit,
                stop_price: ticket.stop_price,
                execution: ticket.execution,
                time_in_force: Some(ticket.time_in_force),
            });
        }
        let symbol = self
            .symbol
            .ok_or_else(|| Failure::input("--symbol is required"))?;
        Ok(TicketParts {
            symbol,
            legs: self.legs,
            quantity: self.quantity.unwrap_or(1),
            limit: self.limit.read(),
            stop_price: None,
            execution: None,
            time_in_force: None,
        })
    }
}

pub struct TicketParts {
    pub symbol: String,
    pub legs: Vec<OrderLeg>,
    pub quantity: u32,
    pub limit: Option<OrderLimit>,
    pub stop_price: Option<i64>,
    pub execution: Option<OrderExecution>,
    pub time_in_force: Option<TimeInForce>,
}

pub fn settlement(value: &str) -> Settlement {
    match value {
        "am" => Settlement::Am,
        _ => Settlement::Pm,
    }
}

fn parse_leg(value: &str) -> Result<OrderLeg, String> {
    let mut fields = value.splitn(3, ',');
    let (Some(instruction), Some(quantity), Some(symbol)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return Err("expected INSTRUCTION,QUANTITY,SYMBOL".into());
    };
    let instruction = match instruction {
        "buyToOpen" => Instruction::BuyToOpen,
        "sellToOpen" => Instruction::SellToOpen,
        "buyToClose" => Instruction::BuyToClose,
        "sellToClose" => Instruction::SellToClose,
        _ => {
            return Err(
                "instruction must be buyToOpen, sellToOpen, buyToClose, or sellToClose".into(),
            );
        }
    };
    let quantity = quantity.parse().map_err(|_| "leg quantity must be a u32")?;
    Ok(OrderLeg {
        symbol: symbol.into(),
        quantity,
        instruction,
    })
}
