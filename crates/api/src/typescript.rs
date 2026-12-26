//! Keeps `web/src/api.gen.ts` in step with this crate.
//! Regenerate with `GRIDDLE_UPDATE_TYPES=1 cargo test -p griddle-api`.
use std::{env, fs, path::Path};

use ts_rs::{Config, TS};

use crate::*;

const ROUTES: &[(&str, &str)] = &[
    ("HEALTH", routes::HEALTH),
    ("EXPIRATIONS", routes::EXPIRATIONS),
    ("OPTION_CHAIN", routes::OPTION_CHAIN),
    ("QUOTES", routes::QUOTES),
    ("ANALYZE", routes::ANALYZE),
    ("ORDER_PREVIEW", routes::ORDER_PREVIEW),
    ("ORDER_SUBMIT", routes::ORDER_SUBMIT),
    ("ANALYZE_BATCH", routes::ANALYZE_BATCH),
    ("BATCH_PREVIEW", routes::BATCH_PREVIEW),
    ("BATCH_SUBMIT", routes::BATCH_SUBMIT),
    ("OPEN_ORDERS", routes::OPEN_ORDERS),
    ("ORDER_HISTORY", routes::ORDER_HISTORY),
    ("CANCEL_ORDER", routes::CANCEL_ORDER),
    ("IMPORT_ORDERS", routes::IMPORT_ORDERS),
    ("STRATEGIES", routes::STRATEGIES),
    ("STRATEGY_ACCOUNT", routes::STRATEGY_ACCOUNT),
    ("TRACKED_POSITIONS", routes::TRACKED_POSITIONS),
    ("ANALYZE_POSITION", routes::ANALYZE_POSITION),
    ("ROLL_POSITION", routes::ROLL_POSITION),
    ("POSITION_PRICE_HISTORY", routes::POSITION_PRICE_HISTORY),
    ("ASSIGN_ORDER", routes::ASSIGN_ORDER),
    ("POSITION_STRATEGY", routes::POSITION_STRATEGY),
    ("POSITIONS", routes::POSITIONS),
    ("STRATEGY_GROUPS", routes::STRATEGY_GROUPS),
    ("RENAME_STRATEGY_GROUP", routes::RENAME_STRATEGY_GROUP),
    ("UNGROUP_STRATEGY", routes::UNGROUP_STRATEGY),
    ("TOKEN", routes::TOKEN),
    ("TOKEN_APP", routes::TOKEN_APP),
    ("TOKEN_EXPORT", routes::TOKEN_EXPORT),
    ("TOKEN_AUTO_REFRESH", routes::TOKEN_AUTO_REFRESH),
    ("SIGN_IN", routes::SIGN_IN),
    ("SIGN_IN_REDIRECT", routes::SIGN_IN_REDIRECT),
    ("SCHWAB_CREDENTIALS", routes::SCHWAB_CREDENTIALS),
    ("SCHWAB_ACCOUNTS", routes::SCHWAB_ACCOUNTS),
    ("SECRETS", routes::SECRETS),
    ("JOBS", routes::JOBS),
    ("JOB_HISTORY", routes::JOB_HISTORY),
    ("JOB_SCHEDULE", routes::JOB_SCHEDULE),
    ("RUN_JOB", routes::RUN_JOB),
    ("RENAME_JOB", routes::RENAME_JOB),
    ("SESSION", routes::SESSION),
    ("LOGIN_CODE", routes::LOGIN_CODE),
];

macro_rules! declarations {
    ($config:expr, $($name:ty),+ $(,)?) => {
        vec![$(<$name as TS>::decl($config)),+]
    };
}

fn generate() -> String {
    // JSON numbers: every wire integer stays within 2^53.
    let config = Config::new().with_large_int("number");
    let mut output = String::from(
        "// Generated from crates/api. Do not edit.\n\
         // Regenerate: GRIDDLE_UPDATE_TYPES=1 cargo test -p griddle-api\n\n",
    );
    output.push_str(&format!("export const PRICE_SCALE = {PRICE_SCALE};\n\n"));
    output.push_str(&format!(
        "export const DEFAULT_CALLBACK_URL = \"{DEFAULT_CALLBACK_URL}\";\n\n"
    ));
    output.push_str("export const routes = {\n");
    for (name, path) in ROUTES {
        output.push_str(&format!("  {name}: \"{path}\",\n"));
    }
    output.push_str("} as const;\n");
    let declarations = declarations!(
        &config,
        AddAppRequest,
        AnalyzePositionRequest,
        AnalyzePositionResponse,
        AnalyzeRequest,
        AnalyzeResponse,
        ApiError,
        AppCredentialsSource,
        AuthState,
        AuthStatus,
        AutoRefreshRequest,
        Breakeven,
        CancelOrderRequest,
        CancelOrderResponse,
        CancellationState,
        ChainContract,
        ContractLeg,
        CreateStrategyGroupRequest,
        CurveKind,
        CurvePoint,
        ErrorCode,
        Expiration,
        ExpirationKey,
        ExpirationsRequest,
        ExpirationsResponse,
        ExportTokenResponse,
        FeedStatus,
        HealthResponse,
        Instruction,
        Job,
        JobHistoryRequest,
        JobHistoryResponse,
        JobId,
        JobKey,
        JobOutcome,
        JobRun,
        JobScheduleRequest,
        JobNeed,
        JobSetting,
        JobStep,
        JobTrigger,
        JobsResponse,
        LimitPricing,
        LoginCodeResponse,
        OpenOrdersResponse,
        OptionChainRequest,
        OptionChainResponse,
        OptionContract,
        OptionRight,
        OrderExecution,
        OrderFill,
        OrderHistoryRequest,
        OrderHistoryResponse,
        OrderLeg,
        OrderLimit,
        OrderPreviewRequest,
        OrderPreviewResponse,
        OrderStatus,
        OrderSummary,
        OrderTicket,
        PackageMarket,
        PayoffBound,
        PayoffCurve,
        PayoffTable,
        PayoffTableRow,
        PositionGreeks,
        PositionLegPrice,
        PositionPriceHistoryRequest,
        PositionPriceHistoryResponse,
        PositionPriceSample,
        TableSize,
        Position,
        PositionsResponse,
        PriceEffect,
        Quote,
        QuotesRequest,
        QuotesResponse,
        RefreshAttempt,
        RefreshOutcome,
        RenameStrategyGroupRequest,
        RenameJobRequest,
        RollPositionRequest,
        RollPositionResponse,
        RunJobRequest,
        SchwabAccount,
        SchwabAccounts,
        SelectSchwabAccount,
        SaveSecretRequest,
        SecretProvider,
        SecretState,
        SecretStatus,
        SecretText,
        SessionRequest,
        SessionResponse,
        SetTokenRequest,
        Settlement,
        SignInRedirectRequest,
        SignInRequest,
        SignInResponse,
        SpotRange,
        StrategyGroup,
        StrategyGroupResponse,
        StrategyGroupsResponse,
        StrategyType,
        StreamState,
        StreamStatus,
        SubmissionState,
        SubmitOrderRequest,
        SubmitOrderResponse,
        TimeInForce,
        TokenStatus,
        UngroupStrategyRequest,
        AssignOrderRequest,
        CreateTrackedPositionRequest,
        ImportOrdersRequest,
        ImportOrdersResponse,
        AnalyzeBatchRequest,
        BatchOrder,
        BatchPreviewRequest,
        BatchPreviewResponse,
        SubmitBatchRequest,
        SubmitBatchResponse,
        OrderRole,
        LegPrice,
        NetContract,
        PositionContract,
        PositionDraft,
        PositionOrder,
        PositionState,
        PositionSummary,
        PositionView,
        SavePositionStrategyRequest,
        SaveStrategyRequest,
        SaveStrategyAccountRequest,
        StrategyAccountSelection,
        Strategy,
        TrackedPosition,
        TradeIntent,
        TradeMode,
    );
    for declaration in declarations {
        output.push_str("\nexport ");
        output.push_str(&declaration.replace(" \n", "\n"));
        output.push('\n');
    }
    output
}

#[test]
fn every_wire_type_is_generated() {
    let sources = [
        include_str!("lib.rs"),
        include_str!("access.rs"),
        include_str!("batches.rs"),
        include_str!("jobs.rs"),
        include_str!("market.rs"),
        include_str!("orders.rs"),
        include_str!("payoff.rs"),
    ];
    let generated = generate();
    for line in sources.iter().flat_map(|source| source.lines()) {
        let Some(rest) = line
            .strip_prefix("pub struct ")
            .or_else(|| line.strip_prefix("pub enum "))
        else {
            continue;
        };
        let name = rest
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap();
        assert!(
            generated.contains(&format!("export type {name} =")),
            "{name} is missing from the TypeScript list"
        );
    }
    for line in include_str!("lib.rs").lines() {
        if let Some(rest) = line.trim().strip_prefix("pub const ")
            && let Some((name, _)) = rest.split_once(": &str = \"/v1/")
        {
            assert!(
                ROUTES.iter().any(|(listed, _)| *listed == name),
                "route {name} is missing from the TypeScript list"
            );
        }
    }
}

#[test]
fn committed_typescript_is_current() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/src/api.gen.ts");
    let generated = generate();
    if env::var_os("GRIDDLE_UPDATE_TYPES").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &generated).unwrap();
    }
    let committed = fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == generated,
        "web/src/api.gen.ts is stale; run GRIDDLE_UPDATE_TYPES=1 cargo test -p griddle-api"
    );
}
