//! Several orders reviewed and sent as one trade.

use super::*;

const HIGH: &str = "SPXW  300118C05100000";

fn order(symbol: &str, instruction: &str, price: i64) -> Value {
    let effect = if instruction.starts_with("buy") {
        "debit"
    } else {
        "credit"
    };
    json!({
        "symbol":"SPX","quantity":1,"timeInForce":"day",
        "legs":[{"symbol":symbol,"quantity":1,"instruction":instruction}],
        "limit":{"effect":effect,"price":price}
    })
}

async fn strategy(app: &Router, fixture: &Fixture) -> Value {
    let body = json!({"name":"Double calendar"});
    ok(app, fixture.request(api::routes::STRATEGIES, Some(body))).await["strategyId"].clone()
}

fn review(fixture: &Fixture, tickets: Value, trade: &Value) -> Request<Body> {
    let mut body = trade.clone();
    body["tickets"] = tickets;
    fixture.request(api::routes::BATCH_PREVIEW, Some(body))
}

fn send_batch(fixture: &Fixture, review: &Value, key: &str) -> Request<Body> {
    fixture.request(
        api::routes::BATCH_SUBMIT,
        Some(json!({"batchId":review["batchId"],"idempotencyKey":key})),
    )
}

async fn tracked(app: &Router, fixture: &Fixture) -> Value {
    ok(app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await
}

fn kinds(sent: &Value) -> Vec<&str> {
    let orders = sent["orders"].as_array().unwrap();
    orders
        .iter()
        .map(|each| match each["kind"].as_str().unwrap() {
            "sent" => each["order"]["submissionState"].as_str().unwrap(),
            _ => "unsent",
        })
        .collect()
}

#[tokio::test]
async fn a_paper_batch_books_every_order_in_one_new_position_once() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let trade = json!({"mode":"paper","strategyId":strategy(&app, &fixture).await});
    let tickets = json!([
        order(SYMBOL, "buyToOpen", 100_000),
        order(CALENDAR_BACK, "sellToOpen", 120_000),
        order(HIGH, "buyToOpen", 5_000),
    ]);
    let reviewed = ok(&app, review(&fixture, tickets, &trade)).await;
    // 1,000 paid, 1,200 received and 50 paid.
    assert_eq!(reviewed["netDebitCents"], -15_000);
    assert_eq!(reviewed["orders"].as_array().unwrap().len(), 3);
    assert_eq!(reviewed["orders"][0]["netDebitCents"], 100_000);
    assert_eq!(reviewed["warnings"], json!([]));
    assert_eq!(tracked(&app, &fixture).await, json!([]));

    let sent = ok(&app, send_batch(&fixture, &reviewed, "first")).await;
    assert_eq!(kinds(&sent), ["paper"; 3]);
    assert_eq!(
        ok(&app, send_batch(&fixture, &reviewed, "first")).await,
        sent
    );
    let (status, _) = request(&app, send_batch(&fixture, &reviewed, "second")).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let positions = tracked(&app, &fixture).await;
    assert_eq!(positions.as_array().unwrap().len(), 1);
    assert_eq!(positions[0]["positionId"], sent["positionId"]);
    assert_eq!(positions[0]["name"], "Double calendar");
    let booked = positions[0]["orders"].as_array().unwrap().iter();
    let symbols: Vec<_> = booked
        .map(|each| each["order"]["ticket"]["legs"][0]["symbol"].clone())
        .collect();
    assert_eq!(symbols, [SYMBOL, CALENDAR_BACK, HIGH]);
    assert_eq!(positions[0]["summary"]["entryDebitCents"], -15_000);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_paper_batch_that_cannot_be_booked_whole_leaves_nothing() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let trade = json!({"mode":"paper","strategyId":strategy(&app, &fixture).await});
    let tickets = json!([
        order(SYMBOL, "buyToOpen", 100_000),
        order(HIGH, "buyToOpen", 5_000),
    ]);
    let reviewed = ok(&app, review(&fixture, tickets, &trade)).await;
    // Its second order goes on its own first.
    let taken = reviewed["orders"][1]["previewId"].as_str().unwrap();
    ok(&app, submit(&fixture, taken, "alone")).await;
    let (status, refused) = request(&app, send_batch(&fixture, &reviewed, "batch")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let positions = tracked(&app, &fixture).await;
    assert_eq!(positions.as_array().unwrap().len(), 1);
    assert_eq!(positions[0]["orders"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_batch_with_a_stale_market_review_sends_no_orders() {
    let fixture = Fixture::new().await;
    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Stale;
    let app = fixture.router(&fixture.host().await);
    let mut market = order(SYMBOL, "buyToOpen", 0);
    market["execution"] = json!("market");
    market["limit"] = Value::Null;
    let tickets = json!([order(CALENDAR_BACK, "buyToOpen", 120_000), market]);
    for trade in [
        json!({"mode":"live"}),
        json!({"mode":"paper","strategyId":strategy(&app, &fixture).await}),
    ] {
        let reviewed = ok(&app, review(&fixture, tickets.clone(), &trade)).await;
        assert!(reviewed["orders"][0].get("submitBlockedReason").is_none());
        let warning = reviewed["orders"][1]["submitBlockedReason"]
            .as_str()
            .unwrap();
        let (status, refused) = request(&app, send_batch(&fixture, &reviewed, "stale-batch")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        assert_eq!(refused["message"], warning);
        assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
        assert_eq!(tracked(&app, &fixture).await, json!([]));
    }
}

#[tokio::test]
async fn a_paper_adjustment_batch_can_close_one_contract_then_open_another() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let strategy_id = strategy(&app, &fixture).await;
    let opening = ok(
        &app,
        review(
            &fixture,
            json!([order(SYMBOL, "buyToOpen", 100_000)]),
            &json!({"mode":"paper","strategyId":strategy_id}),
        ),
    )
    .await;
    let position = ok(&app, send_batch(&fixture, &opening, "opening")).await;
    let tickets = json!([
        order(SYMBOL, "sellToClose", 90_000),
        order(CALENDAR_BACK, "buyToOpen", 120_000),
    ]);
    let adjustment = ok(
        &app,
        review(
            &fixture,
            tickets,
            &json!({"mode":"paper","positionId":position["positionId"]}),
        ),
    )
    .await;
    let booked = ok(&app, send_batch(&fixture, &adjustment, "adjustment")).await;
    assert_eq!(kinds(&booked), ["paper", "paper"]);
    let positions = tracked(&app, &fixture).await;
    assert_eq!(positions[0]["state"], "open");
    assert_eq!(positions[0]["contracts"][0]["symbol"], CALENDAR_BACK);
}

#[tokio::test]
async fn a_live_batch_is_sent_in_order_and_stops_at_the_first_refusal() {
    let fixture = Fixture::new().await;
    fixture.mock.many_orders.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let trade = json!({"mode":"live"});
    let tickets = json!([
        order(SYMBOL, "buyToOpen", 100_000),
        order(HIGH, "sellToOpen", 5_000),
        order(CALENDAR_BACK, "buyToOpen", 120_000),
    ]);
    let reviewed = ok(&app, review(&fixture, tickets.clone(), &trade)).await;
    let warnings = reviewed["warnings"].to_string();
    assert!(
        warnings.contains("fills each order on its own"),
        "{warnings}"
    );
    assert!(
        warnings.contains("Order 2 has unlimited risk"),
        "{warnings}"
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    let sent = ok(&app, send_batch(&fixture, &reviewed, "whole")).await;
    assert_eq!(kinds(&sent), ["accepted"; 3]);
    assert_eq!(
        *fixture.mock.sent_symbols.lock().unwrap(),
        [SYMBOL, HIGH, CALENDAR_BACK]
    );
    let positions = tracked(&app, &fixture).await;
    assert_eq!(positions.as_array().unwrap().len(), 1);
    assert_eq!(positions[0]["name"], "SPX");
    assert_eq!(positions[0]["orders"].as_array().unwrap().len(), 3);

    *fixture.mock.refuse_after.lock().unwrap() = Some(4);
    let reviewed = ok(&app, review(&fixture, tickets, &trade)).await;
    let sent = ok(&app, send_batch(&fixture, &reviewed, "cut")).await;
    assert_eq!(kinds(&sent), ["accepted", "rejected", "unsent"]);
    assert_eq!(
        sent["orders"][2]["reason"],
        "Not sent, because an earlier order was not accepted"
    );
    // A repeat reads the outcome. It does not send the rest.
    assert_eq!(ok(&app, send_batch(&fixture, &reviewed, "cut")).await, sent);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn an_unknown_outcome_also_stops_a_live_batch() {
    let fixture = Fixture::new().await;
    fixture.mock.many_orders.store(true, Ordering::SeqCst);
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let tickets = json!([
        order(SYMBOL, "buyToOpen", 100_000),
        order(HIGH, "buyToOpen", 5_000),
    ]);
    let reviewed = ok(&app, review(&fixture, tickets, &json!({"mode":"live"}))).await;
    let sent = ok(&app, send_batch(&fixture, &reviewed, "lost")).await;
    assert_eq!(kinds(&sent), ["unknown", "unsent"]);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

/// A live host, and a review of two orders that buy a call each.
async fn two_live(fixture: &Fixture) -> (Router, Value) {
    fixture.mock.many_orders.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let tickets = json!([
        order(SYMBOL, "buyToOpen", 100_000),
        order(HIGH, "buyToOpen", 5_000),
    ]);
    let reviewed = ok(&app, review(fixture, tickets, &json!({"mode":"live"}))).await;
    (app, reviewed)
}

#[tokio::test]
async fn a_live_batch_sends_nothing_when_a_later_order_can_no_longer_go() {
    let fixture = Fixture::new().await;
    let (app, reviewed) = two_live(&fixture).await;
    let second = reviewed["orders"][1]["previewId"].as_str().unwrap();
    ok(&app, submit(&fixture, second, "alone")).await;
    let (status, refused) = request(&app, send_batch(&fixture, &reviewed, "batch")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(*fixture.mock.sent_symbols.lock().unwrap(), [HIGH]);
    assert_eq!(tracked(&app, &fixture).await, json!([]));
}

#[tokio::test]
async fn an_order_refused_after_it_was_accepted_stops_a_live_batch() {
    let fixture = Fixture::new().await;
    let (app, reviewed) = two_live(&fixture).await;
    *fixture.mock.status_on_read.lock().unwrap() = Some("REJECTED");
    let sent = ok(&app, send_batch(&fixture, &reviewed, "late")).await;
    assert_eq!(kinds(&sent), ["accepted", "unsent"]);
    assert_eq!(sent["orders"][0]["order"]["status"], "rejected");
    assert_eq!(*fixture.mock.sent_symbols.lock().unwrap(), [SYMBOL]);
}

#[tokio::test]
async fn a_failed_read_of_an_accepted_order_does_not_stop_a_live_batch() {
    let fixture = Fixture::new().await;
    let (app, reviewed) = two_live(&fixture).await;
    fixture.mock.fail_order_reads.store(true, Ordering::SeqCst);
    let sent = ok(&app, send_batch(&fixture, &reviewed, "unread")).await;
    assert_eq!(kinds(&sent), ["accepted"; 2]);
}

#[tokio::test]
async fn unclear_fills_of_one_closing_order_do_not_stop_the_next() {
    let fixture = Fixture::new().await;
    let (app, reviewed) = two_live(&fixture).await;
    let opened = ok(&app, send_batch(&fixture, &reviewed, "open")).await;
    let db = database(fixture.directory.path());
    db.execute("DELETE FROM fills", []).unwrap();
    db.execute(
        "UPDATE order_history SET terminal=1, body=json_set(body,
         '$.status','filled','$.filledQuantity',1,'$.remainingQuantity',0)",
        [],
    )
    .unwrap();
    let trade = json!({"mode":"live","positionId":opened["positionId"]});
    let tickets = json!([
        order(SYMBOL, "sellToClose", 100_000),
        order(HIGH, "sellToClose", 5_000),
    ]);
    let reviewed = ok(&app, review(&fixture, tickets, &trade)).await;
    *fixture.mock.status_on_read.lock().unwrap() = Some("FILLED");
    let sent = ok(&app, send_batch(&fixture, &reviewed, "close")).await;
    assert_eq!(sent["orders"][0]["order"]["status"], "filled", "{sent}");
    assert_eq!(kinds(&sent), ["accepted"; 2], "{sent}");
}

#[tokio::test]
async fn a_preview_that_expires_while_a_batch_is_sent_is_still_sent() {
    let fixture = Fixture::new().await;
    let (app, reviewed) = two_live(&fixture).await;
    let mock = &fixture.mock;
    mock.hold_next_order_read.store(true, Ordering::SeqCst);
    let body = send_batch(&fixture, &reviewed, "slow");
    let sending = tokio::spawn(async move { ok(&app, body).await });
    mock.order_read_held.notified().await;
    let changed = database(fixture.directory.path())
        .execute(
            "UPDATE previews SET body=json_set(body,'$.response.expiresAt',?1) WHERE id=?2",
            (
                Utc::now().timestamp_millis(),
                reviewed["orders"][1]["previewId"].as_str().unwrap(),
            ),
        )
        .unwrap();
    assert_eq!(changed, 1);
    mock.release_order_read.notify_one();
    assert_eq!(kinds(&sending.await.unwrap()), ["accepted"; 2]);
}

#[tokio::test]
async fn a_repeat_waits_for_a_batch_and_reads_why_it_stopped() {
    let fixture = Fixture::new().await;
    let (app, reviewed) = two_live(&fixture).await;
    let mock = &fixture.mock;
    mock.hold_next_order_read.store(true, Ordering::SeqCst);
    let start = |key: &str| {
        let (app, body) = (app.clone(), send_batch(&fixture, &reviewed, key));
        tokio::spawn(async move { ok(&app, body).await })
    };
    let first = start("same");
    mock.order_read_held.notified().await;
    // The first order is at Schwab, and the second goes out on its own.
    let repeat = start("same");
    let second = reviewed["orders"][1]["previewId"].as_str().unwrap();
    ok(&app, submit(&fixture, second, "alone")).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!repeat.is_finished());
    mock.release_order_read.notify_one();
    let first = first.await.unwrap();
    assert_eq!(kinds(&first), ["accepted", "unsent"]);
    assert_eq!(first["orders"][1]["reason"], "Preview already submitted");
    assert_eq!(repeat.await.unwrap()["orders"][1], first["orders"][1]);
    assert_eq!(mock.sends.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_batch_cut_off_by_a_restart_does_not_go_on() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let (app, reviewed) = two_live(&fixture).await;
    ok(&app, send_batch(&fixture, &reviewed, "cut")).await;
    drop(app);
    // What the host had stored when it handed the first order to Schwab.
    let (state, summary) = fixture.mock.captured_send.lock().unwrap().clone().unwrap();
    let db = database(fixture.directory.path());
    db.execute("UPDATE order_intents SET phase='sending',state=?1", [state])
        .unwrap();
    db.execute("UPDATE order_history SET body=?1", [summary])
        .unwrap();
    db.execute("UPDATE order_batches SET stopped=NULL", [])
        .unwrap();
    let app = fixture.router(&fixture.host().await);
    let sent = ok(&app, send_batch(&fixture, &reviewed, "cut")).await;
    assert_eq!(kinds(&sent), ["unknown", "unsent"]);
    assert_eq!(sent["orders"][1]["reason"], "This order was not sent");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn legs_that_would_roll_into_one_contract_are_refused() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let trade = json!({"mode":"paper","strategyId":strategy(&app, &fixture).await});
    let tickets = json!([
        order(SYMBOL, "sellToOpen", 100_000),
        order(CALENDAR_BACK, "buyToOpen", 120_000),
    ]);
    let reviewed = ok(&app, review(&fixture, tickets, &trade)).await;
    let sent = ok(&app, send_batch(&fixture, &reviewed, "calendar")).await;
    let roll = json!({"positionId":sent["positionId"],"orderId":null,"date":null});
    let roll = fixture.request(api::routes::ROLL_POSITION, Some(roll));
    let (status, refused) = request(&app, roll).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = refused["message"].as_str().unwrap();
    assert!(message.contains("Roll each in an order of its own"));
}

#[tokio::test]
async fn orders_that_cannot_go_together_are_refused_at_review() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let trade = json!({"mode":"live"});
    let buy = order(SYMBOL, "buyToOpen", 100_000);
    for (tickets, reason) in [
        (json!([]), "one to eight orders"),
        (
            json!([buy, order(SYMBOL, "sellToOpen", 100_000)]),
            "against each other",
        ),
        (
            json!([buy, order(HIGH, "sellToClose", 5_000)]),
            "Select a position",
        ),
    ] {
        let (status, refused) = request(&app, review(&fixture, tickets, &trade)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        let message = refused["message"].as_str().unwrap();
        assert!(message.contains(reason), "{message}");
    }
}

#[tokio::test]
async fn drafts_are_valued_together_with_and_without_a_position() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let draft = |symbol: &str, instruction: &str, limit: Option<i64>| {
        let mut draft = order(symbol, instruction, limit.unwrap_or(1));
        if limit.is_none() {
            draft["limit"] = Value::Null;
        }
        draft
    };
    // The long call is bought at its limit, and the short one sold at its mark.
    let drafts = json!([
        draft(SYMBOL, "buyToOpen", Some(90_000)),
        draft(CALENDAR_BACK, "sellToOpen", None),
    ]);
    let body = json!({"symbol":"SPX","drafts":drafts});
    let value = ok(
        &app,
        fixture.request(api::routes::ANALYZE_BATCH, Some(body)),
    )
    .await;
    assert_eq!(value["netDebitCents"], -30_000);
    assert_eq!(value["market"], Value::Null);
    assert!(!value["curves"].as_array().unwrap().is_empty());

    let created = ok(
        &app,
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({"name":"Index position","symbol":"SPX","mode":"paper"})),
        ),
    )
    .await;
    let trade = json!({"mode":"paper","positionId":created["positionId"]});
    let held = json!([order(HIGH, "buyToOpen", 5_000)]);
    let reviewed = ok(&app, review(&fixture, held, &trade)).await;
    ok(&app, send_batch(&fixture, &reviewed, "held")).await;
    let analyze = |view: &str| {
        fixture.request(
            api::routes::ANALYZE_POSITION,
            Some(json!({"positionId":created["positionId"],"view":view,"drafts":drafts})),
        )
    };
    let whole = ok(&app, analyze("combined")).await;
    assert_eq!(whole["view"], "combined");
    assert_eq!(whole["analysis"]["netDebitCents"], -25_000);
    assert_eq!(whole["contracts"].as_array().unwrap().len(), 3);
    let alone = ok(&app, analyze("order")).await;
    assert_eq!(alone["analysis"]["netDebitCents"], -30_000);
}
