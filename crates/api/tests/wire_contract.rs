use std::fmt::Debug;

use griddle_api::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn round_trip<T: DeserializeOwned + Serialize + PartialEq + Debug>(wire: Value) -> T {
    let decoded: T = serde_json::from_value(wire.clone()).unwrap();
    let encoded = serde_json::to_value(&decoded).unwrap();
    assert_eq!(encoded, wire);
    assert_eq!(serde_json::from_value::<T>(encoded).unwrap(), decoded);
    decoded
}

#[test]
fn health_and_errors_use_camel_case() {
    round_trip::<HealthResponse>(json!({
        "auth": {
            "state": "authorizationRequired",
            "accessTokenExpiresAt": null,
            "refreshTokenExpiresAt": 1798808400000_i64
        },
        "stream": { "state": "disconnected", "lastQuoteAt": null }
    }));
    round_trip::<ApiError>(json!({
        "code": "previewExpired", "message": "Preview expired"
    }));
}

#[test]
fn same_day_expirations_keep_their_root_and_settlement() {
    let am = json!({"date": "2027-01-15", "root": "SPX", "settlement": "am"});
    let pm = json!({"date": "2027-01-15", "root": "SPXW", "settlement": "pm"});
    let response = round_trip::<ExpirationsResponse>(json!({
        "symbol": "$SPX",
        "expirations": [
            {"key": am, "settlementAt": 1800023400000_i64, "daysToExpiration": 22},
            {"key": pm, "settlementAt": null, "daysToExpiration": 22}
        ]
    }));
    assert_ne!(response.expirations[0].key, response.expirations[1].key);
    let query = round_trip::<OptionChainRequest>(json!({
        "symbol": "$SPX", "date": "2027-01-15", "root": "SPXW", "settlement": "pm"
    }));
    assert_eq!(query.expiration, response.expirations[1].key);
}

#[test]
fn quote_poll_distinguishes_zero_bid_from_missing_ask() {
    let quote = json!({
        "symbol": "SPXW  270115P06900000", "bid": 0, "ask": null, "last": null,
        "mark": 10000, "price": 10000, "change": null, "changePercent": null, "impliedVolatility": 0.125,
        "delta": null, "theta": null, "gamma": null, "vega": null, "rho": null, "volume": 12, "openInterest": null, "quoteAt": 1798808400000_i64, "feed": "delayed"
    });
    let response = round_trip::<QuotesResponse>(json!({
        "capturedAt": 1798808400000_i64,
        "quotes": [quote],
        "unavailableSymbols": ["$SPX"]
    }));
    assert_eq!(response.quotes[0].bid, Some(0));
    assert_eq!(response.quotes[0].ask, None);
}

#[test]
fn chain_preserves_contract_metadata_and_underlying_quote() {
    let expiration = json!({
        "key": {"date": "2027-01-15", "root": "SPXW", "settlement": "pm"},
        "settlementAt": null,
        "daysToExpiration": 22
    });
    let chain = round_trip::<OptionChainResponse>(json!({
        "symbol": "$SPX", "expiration": expiration, "capturedAt": 1798808400000_i64,
        "underlyingQuote": {
            "symbol": "$SPX", "bid": null, "ask": null, "last": 69_000_000,
            "mark": null, "price": 69_000_000, "change": null, "changePercent": null, "impliedVolatility": null,
            "delta": null, "theta": null, "gamma": null, "vega": null, "rho": null, "volume": 12, "openInterest": null, "quoteAt": 1798808400000_i64, "feed": "live"
        },
        "contracts": [{
            "contract": {
                "symbol": "SPXW  270115P06900000", "expiration": expiration,
                "strike": 69_000_000, "right": "put", "multiplier": 100, "priceTick": 500
            },
            "quote": null
        }]
    }));
    assert_eq!(chain.underlying_quote.unwrap().last, Some(69_000_000));
    assert_eq!(chain.contracts[0].contract.expiration, chain.expiration);
}

#[test]
fn payoff_distinguishes_finite_unbounded_and_unknown_values() {
    round_trip::<AnalyzeRequest>(json!({
        "symbol": "$SPX",
        "legs": [{"symbol": "SPXW  270115P06900000", "quantity": 1, "instruction": "sellToOpen"}],
        "quantity": 2,
        "limit": {"effect": "credit", "price": 30000},
        "valuationAt": null,
        "ivMultiplier": 1.5,
        "range": {"low": 68_000_000, "high": 70_000_000},
        "table": {"rows": 21, "columns": 12}
    }));
    let response = round_trip::<AnalyzeResponse>(json!({
        "averageIvBps": 1130,
        "market": null,
        "legMarks": [10000, null],
        "limitVsMid": -5000,
        "chanceOfProfit": 0.625,
        "greeks": {"delta": -1.5, "gamma": 0.25, "theta": 90.5, "vega": 12.0, "rho": 0.5},
        "rangePercent": 1.5,
        "table": {
            "dates": [1798808400000_i64],
            "rows": [{"spot": 69_000_000, "profitLossCents": [null]}]
        },
        "asOf": 1798808400000_i64,
        "frontExpiryAt": null,
        "netDebitCents": -60000,
        "maxProfit": {"kind": "finite", "cents": 0},
        "maxLoss": {"kind": "unbounded"},
        "breakevens": [{"kind": "interval", "low": 69_000_000, "high": null}],
        "curves": [{
            "kind": "projected",
            "valuationAt": 1798808400000_i64,
            "estimated": true,
            "breakevens": [{"kind": "point", "spot": 69_000_000}],
            "points": [{"spot": 69_000_000, "profitLossCents": null}]
        }],
        "strategyType": "doubleDiagonal",
        "estimated": true
    }));
    assert_eq!(response.max_profit, Some(PayoffBound::Finite { cents: 0 }));
    assert_eq!(response.max_loss, Some(PayoffBound::Unbounded));
    assert_eq!(response.curves[0].points[0].profit_loss_cents, None);
}

#[test]
fn order_wire_contract_preserves_reconciliation_and_partial_fills() {
    round_trip::<SubmitOrderRequest>(json!({"previewId": "preview-1", "idempotencyKey": "key-1"}));
    round_trip::<CancelOrderRequest>(json!({"orderId": "local-1"}));
    let ticket = json!({
        "symbol": "$SPX",
        "legs": [{"symbol": "SPXW  270115P06900000", "quantity": 1, "instruction": "sellToClose"}],
        "quantity": 2, "limit": {"effect": "credit", "price": 10000}, "timeInForce": "day"
    });
    round_trip::<OrderPreviewResponse>(json!({
        "previewId": "preview-1", "createdAt": 1000, "expiresAt": 31000, "reviewExpiresAt": 31000,
        "trade": {"mode": "live", "role": "closing", "strategyId": null, "positionId": "pos-1"},
        "schwabStrategyType": "NONE",
        "ticket": ticket, "strategyType": "single", "netDebitCents": -20000,
        "feesCents": null, "buyingPowerChangeCents": null, "maxProfit": null,
        "maxLoss": null, "warnings": [],
        "estimated": false
    }));
    let order = json!({
        "orderId": "local-1", "brokerOrderId": "123", "enteredAt": 1000,
        "tradeMode": "live", "imported": false, "schwabStrategyType": "NONE",
        "positionId": "pos-1", "strategyId": null, "orderRole": "closing",
        "brokerDuration": "DAY", "brokerOrderType": "LIMIT", "brokerPrice": 10000,
        "strategyType": "single", "ticket": ticket, "submissionState": "accepted",
        "status": "canceled", "rawStatus": "CANCELED", "statusMessage": null,
        "filledQuantity": 1, "remainingQuantity": 0, "midpoint": null,
        "averageFillPrice": 10000, "fillEffect": "credit", "legMarks": [9900],
        "fills": [{"fillId": "fill-1", "symbol": "SPXW  270115P06900000",
                   "instruction": "sellToClose", "quantity": 1, "price": 10000, "filledAt": 1250}],
        "cancelable": false
    });
    round_trip::<CancelOrderResponse>(json!({"cancellationState": "confirmed", "order": order}));
    round_trip::<OrderHistoryResponse>(json!({"orders": [order]}));
    let mut unknown = order;
    unknown["brokerOrderId"] = Value::Null;
    unknown["submissionState"] = json!("unknown");
    unknown["status"] = Value::Null;
    unknown["rawStatus"] = Value::Null;
    unknown["filledQuantity"] = Value::Null;
    unknown["remainingQuantity"] = Value::Null;
    unknown["averageFillPrice"] = Value::Null;
    unknown["fills"] = json!([]);
    round_trip::<SubmitOrderResponse>(json!({"order": unknown, "positionId": "pos-1"}));
}

#[test]
fn strategy_groups_preserve_signed_option_positions() {
    let position = json!({
        "positionId": "position-1", "underlyingSymbol": "$SPX",
        "contract": {
            "symbol": "SPXW  270115P06900000",
            "expiration": {
                "key": {"date": "2027-01-15", "root": "SPXW", "settlement": "pm"},
                "settlementAt": null, "daysToExpiration": 22
            },
            "strike": 69_000_000, "right": "put", "multiplier": 100, "priceTick": 500
        },
        "quantity": -2, "averagePrice": 10000, "mark": null, "profitLossCents": null,
        "profitLossPercent": null, "delta": null, "theta": null,
        "openingLeg": {"symbol": "SPXW  270115P06900000", "quantity": 2, "instruction": "sellToOpen"},
        "closingLeg": null
    });
    round_trip::<PositionsResponse>(json!({"positions": [position]}));
    let groups = round_trip::<StrategyGroupsResponse>(json!({
        "groups": [{
            "groupId": "group-1", "name": "January puts", "symbol": "$SPX",
            "strategyType": "single", "legs": [position], "openedAt": null,
            "daysToExpiration": 22, "netCostCents": -20000, "valueCents": null,
            "profitLossCents": null, "profitLossPercent": null
        }]
    }));
    assert_eq!(groups.groups[0].legs[0].quantity, -2);
}

#[test]
fn token_messages_redact_secrets_and_never_report_them() {
    let request = round_trip::<SetTokenRequest>(json!({
        "token": "fake-token-json", "appKey": "fake-key", "appSecret": null, "remember": false
    }));
    let debug = format!("{request:?}");
    assert!(!debug.contains("fake-"), "{debug}");
    round_trip::<TokenStatus>(json!({
        "connectionId": "connection-1", "connected": true,
        "accessIssuedAt": 1000, "accessExpiresAt": 2000,
        "refreshIssuedAt": 1000, "refreshExpiresAt": null,
        "validUntil": 2000, "warnAt": 1700,
        "refreshAvailable": false, "appCredentials": "none",
        "savedCredentials": true, "savedSession": false, "savedSessionCleanupPending": false,
        "lastRefresh": {"at": 1500, "outcome": "authorizationRequired"},
        "signInExpiresAt": 3000, "signInError": null, "autoRefresh": true,
        "autoRefreshSeconds": 1500
    }));
    round_trip::<AutoRefreshRequest>(json!({"enabled": false}));
    let exported = round_trip::<ExportTokenResponse>(json!({"token": "fake-token-json"}));
    assert!(!format!("{exported:?}").contains("fake-"));
    for debug in [
        format!(
            "{:?}",
            round_trip::<SignInRequest>(json!({
                "appKey": "fake-key", "appSecret": "fake-secret", "remember": true,
                "callbackUrl": DEFAULT_CALLBACK_URL
            }))
        ),
        format!(
            "{:?}",
            round_trip::<SignInResponse>(json!({
                "authorizeUrl": "https://example.invalid/?client_id=fake-key", "expiresAt": 1
            }))
        ),
        format!(
            "{:?}",
            round_trip::<SignInRedirectRequest>(json!({
                "redirectUrl": "https://127.0.0.1:8182/?code=fake-code"
            }))
        ),
        format!(
            "{:?}",
            round_trip::<AddAppRequest>(json!({
                "appKey": "fake-key", "appSecret": "fake-secret", "remember": false
            }))
        ),
    ] {
        assert!(!debug.contains("fake-"), "{debug}");
    }
}

#[test]
fn jobs_name_themselves_and_an_absent_schedule_field_changes_nothing() {
    let run = json!({
        "id": 7, "runId": "run_example", "runIds": ["run_example"],
        "trigger": "scheduled", "outcome": "skipped", "summary": "Nothing to do",
        "startedAt": 1000, "lastStartedAt": 2000, "runs": 3, "durationMs": 4,
        "steps": [{"at": 2000, "error": false, "message": "Looked"}]
    });
    round_trip::<JobsResponse>(json!({"jobs": [{
        "id": "tokenRefresh", "jobId": "job_example", "name": "Token refresh", "enabled": true, "running": false,
        "intervalSeconds": {"value": 1500, "min": 300, "max": 1500},
        "waitingFor": "appCredentials",
        "nextRunAt": null, "lastRun": run
    }]}));
    round_trip::<JobHistoryResponse>(json!({"runs": [run]}));
    round_trip::<JobHistoryRequest>(json!({"job": "orderTracking"}));
    round_trip::<RunJobRequest>(json!({"job": "orderTracking"}));
    let change: JobScheduleRequest =
        serde_json::from_value(json!({"job": "orderTracking", "enabled": false})).unwrap();
    assert_eq!(change.interval_seconds, None);
}
