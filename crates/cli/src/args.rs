use std::{io, path::PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum};
use griddle_api::{
    DEFAULT_HOST_ADDR, Instruction, OrderLeg, OrderLimit, OrderTicket, Price, PriceEffect,
    Settlement, TimeInForce, UnixMillis,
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
    Orders {
        #[command(subcommand)]
        command: OrdersCommand,
    },
    Positions,
    StrategyGroups {
        #[command(subcommand)]
        command: Option<GroupCommand>,
    },
}

#[derive(Subcommand)]
pub enum OrderCommand {
    Preview {
        #[command(flatten)]
        input: TicketInput,
        /// Defaults to day with flags.
        #[arg(long, value_parser = ["day", "gtc"], conflicts_with = "ticket")]
        time_in_force: Option<String>,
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
pub enum OrdersCommand {
    Open,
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
    #[arg(long, requires = "limit_price", value_parser = ["debit", "credit", "even"])]
    limit_effect: Option<String>,
    /// Limit per strategy unit in fixed-point API units.
    #[arg(long, requires = "limit_effect", allow_negative_numbers = true)]
    limit_price: Option<Price>,
}

impl TicketInput {
    pub fn read(self) -> Result<TicketParts, Failure> {
        if let Some(path) = self.ticket {
            let bytes = if path.as_os_str() == "-" {
                io::read_to_string(io::stdin()).map(String::into_bytes)
            } else {
                std::fs::read(path)
            }
            .map_err(|_| Failure::input("could not read the ticket"))?;
            let ticket: OrderTicket = serde_json::from_slice(&bytes)
                .map_err(|err| Failure::input(format!("invalid ticket JSON: {err}")))?;
            return Ok(TicketParts {
                symbol: ticket.symbol,
                legs: ticket.legs,
                quantity: ticket.quantity,
                limit: Some(ticket.limit),
                time_in_force: Some(ticket.time_in_force),
            });
        }
        let symbol = self
            .symbol
            .ok_or_else(|| Failure::input("--symbol is required"))?;
        let limit = self
            .limit_effect
            .zip(self.limit_price)
            .map(|(effect, price)| OrderLimit {
                effect: match effect.as_str() {
                    "debit" => PriceEffect::Debit,
                    "credit" => PriceEffect::Credit,
                    _ => PriceEffect::Even,
                },
                price,
            });
        Ok(TicketParts {
            symbol,
            legs: self.legs,
            quantity: self.quantity.unwrap_or(1),
            limit,
            time_in_force: None,
        })
    }
}

pub struct TicketParts {
    pub symbol: String,
    pub legs: Vec<OrderLeg>,
    pub quantity: u32,
    pub limit: Option<OrderLimit>,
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
