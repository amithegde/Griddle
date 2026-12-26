//! Position results and payoffs through the API.

use super::*;

struct Paper {
    fixture: Fixture,
    app: Router,
    position: String,
}

impl Paper {
    /// An empty Paper position.
    async fn new() -> Self {
        let fixture = Fixture::new().await;
        let app = fixture.router(&fixture.host().await);
        let created = ok(
            &app,
            fixture.request(
                api::routes::TRACKED_POSITIONS,
                Some(json!({"name":"Index position","symbol":"SPX","mode":"paper"})),
            ),
        )
        .await;
        Self {
            position: created["positionId"].as_str().unwrap().to_owned(),
            fixture,
            app,
        }
    }

    async fn review(&self, ticket: &Value) -> Value {
        let request = self.fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":ticket,"trade":{"mode":"paper","positionId":self.position}})),
        );
        ok(&self.app, request).await
    }

    async fn fill(&self, ticket: &Value) {
        let preview = self.review(ticket).await;
        let id = preview["previewId"].as_str().unwrap();
        ok(&self.app, submit(&self.fixture, id, id)).await;
    }

    async fn read(&self) -> Value {
        let request = self.fixture.request(api::routes::TRACKED_POSITIONS, None);
        ok(&self.app, request).await[0].clone()
    }

    async fn analyze(&self, view: Option<&str>, draft: Option<Value>) -> Value {
        let drafts: Vec<_> = draft.into_iter().collect();
        self.analyze_all(view, &drafts).await
    }

    async fn analyze_all(&self, view: Option<&str>, drafts: &[Value]) -> Value {
        let request = self.fixture.request(
            api::routes::ANALYZE_POSITION,
            Some(json!({"positionId":self.position,"view":view,"drafts":drafts})),
        );
        ok(&self.app, request).await
    }
}

fn closing(quantity: u32, price: i64) -> Value {
    let mut ticket = ticket();
    ticket["legs"][0]["instruction"] = json!("sellToClose");
    ticket["limit"] = json!({"effect":"credit","price":price});
    ticket["quantity"] = json!(quantity);
    ticket
}

fn front_profit(analysis: &Value, spot: i64) -> i64 {
    let curve = analysis["curves"]
        .as_array()
        .unwrap()
        .iter()
        .find(|curve| curve["kind"] == "frontExpiry")
        .unwrap();
    curve["points"]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| point["spot"] == spot)
        .unwrap()["profitLossCents"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn a_position_values_its_entry_its_draft_and_its_close_apart() {
    let paper = Paper::new().await;
    let empty = paper.analyze(None, None).await;
    assert_eq!(empty["views"], json!([]));
    assert_eq!(empty["analysis"], Value::Null);

    // Three calls bought at 10.00 and marked at 10.00.
    paper.fill(&ticket()).await;
    let open = paper.read().await;
    assert_eq!(open["summary"]["entryDebitCents"], 300_000);
    assert_eq!(open["summary"]["valueCents"], 300_000);
    assert_eq!(open["summary"]["profitLossCents"], 0);
    assert_eq!(open["summary"]["units"], 3);
    assert_eq!(open["orders"][0]["closingLegs"][0]["quantity"], 3);
    let held = paper.analyze(None, None).await;
    assert_eq!(held["view"], "current");
    assert_eq!(held["views"], json!(["current"]));
    assert_eq!(held["analysis"]["netDebitCents"], 300_000);
    assert_eq!(held["analysis"]["market"], Value::Null);
    assert_eq!(front_profit(&held["analysis"], 50_000_000), -300_000);

    // An adjustment adds to what is held; without a limit its mark, 12.00, prices it.
    let adjustment = json!({
        "legs":[{"symbol":CALENDAR_BACK,"quantity":1,"instruction":"sellToOpen"}],
        "quantity":3
    });
    let combined = paper.analyze(None, Some(adjustment.clone())).await;
    assert_eq!(combined["view"], "combined");
    assert_eq!(combined["analysis"]["netDebitCents"], -60_000);
    assert_eq!(
        combined["contracts"],
        json!([{"symbol":SYMBOL,"quantity":3},{"symbol":CALENDAR_BACK,"quantity":-3}])
    );
    let alone = paper.analyze(Some("order"), Some(adjustment)).await;
    assert_eq!(alone["analysis"]["netDebitCents"], -360_000);
    assert_ne!(alone["analysis"]["market"], Value::Null);

    // Closing everything leaves no line to combine, so it gives the result.
    let exit = closing(3, 80_000);
    let closed = paper.analyze(Some("combined"), Some(exit)).await;
    assert_eq!(closed["view"], "order");
    assert_eq!(closed["views"], json!(["current", "order"]));
    assert_eq!(closed["closedProfitLossCents"], -60_000);

    paper.fill(&closing(1, 120_000)).await;
    let partly = paper.read().await;
    // Paid 3,000, took back 1,200, and two calls at 10.00 remain.
    assert_eq!(partly["summary"]["exitCreditCents"], 120_000);
    assert_eq!(partly["summary"]["profitLossCents"], 20_000);
    let views = paper.analyze(Some("closing"), None).await;
    assert_eq!(views["views"], json!(["current", "entry", "closing"]));
    assert_eq!(views["analysis"]["netDebitCents"], -120_000);
    assert_eq!(views["analysis"]["maxLoss"]["kind"], "unbounded");
    assert_eq!(front_profit(&views["analysis"], 50_000_000), 120_000);
    let held = paper.analyze(None, None).await;
    assert_eq!(held["analysis"]["netDebitCents"], 180_000);
    assert_eq!(held["contracts"][0]["quantity"], 2);
}

#[tokio::test]
async fn an_unknown_position_or_scenario_is_refused() {
    let paper = Paper::new().await;
    for (body, expected) in [
        (json!({"positionId":"pos_missing"}), StatusCode::NOT_FOUND),
        (
            json!({"positionId":paper.position,"rangePercent":90.0}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"positionId":paper.position,"drafts":[{"legs":[],"quantity":1}]}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let request_body = paper
            .fixture
            .request(api::routes::ANALYZE_POSITION, Some(body.clone()));
        assert_eq!(
            request(&paper.app, request_body).await.0,
            expected,
            "{body}"
        );
    }
}

#[tokio::test]
async fn a_review_warns_when_an_opening_leg_opposes_a_holding() {
    let paper = Paper::new().await;
    paper.fill(&ticket()).await;
    let opposes = |preview: &Value| {
        preview["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap().contains("other side"))
    };
    let mut sell = closing(1, 100_000);
    assert!(!opposes(&paper.review(&sell).await));
    sell["legs"][0]["instruction"] = json!("sellToOpen");
    assert!(opposes(&paper.review(&sell).await));
    assert!(!opposes(&paper.review(&ticket()).await));
}

#[tokio::test]
async fn a_market_credit_saved_before_its_direction_was_kept_still_counts_as_received() {
    let paper = Paper::new().await;
    *paper.fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Live;
    let mut sell = ticket();
    sell["legs"][0]["instruction"] = json!("sellToOpen");
    sell["execution"] = json!("market");
    sell["limit"] = Value::Null;
    paper.fill(&sell).await;
    let position = paper.read().await;
    assert_eq!(position["summary"]["entryDebitCents"], -270_000);
    assert_eq!(position["orders"][0]["order"]["legMarks"], json!([100_000]));

    let Paper { fixture, app, .. } = paper;
    drop(app);
    strip_stored(&fixture, "order_history", None, &["fillEffect", "legMarks"]);
    strip_stored(&fixture, "previews", None, &["leg_marks"]);
    let app = fixture.router(&fixture.host().await);
    let positions = ok(&app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await;
    assert_eq!(positions[0]["summary"]["entryDebitCents"], -270_000);
    // A single leg's price is the order's.
    assert_eq!(
        positions[0]["orders"][0]["legPrices"],
        json!([{"price":90_000,"estimated":false}])
    );
}

#[tokio::test]
async fn a_roll_closes_what_is_held_and_opens_it_at_the_next_expiration() {
    let paper = Paper::new().await;
    // Its expirations include one after the held contract's.
    paper
        .fixture
        .mock
        .chain_priced
        .store(true, Ordering::SeqCst);
    paper.fill(&ticket()).await;
    let roll = async |body: Value| {
        let sent = paper
            .fixture
            .request(api::routes::ROLL_POSITION, Some(body));
        request(&paper.app, sent).await
    };
    let whole = json!({"positionId":paper.position});
    let (status, rolled) = roll(whole).await;
    assert_eq!(status, StatusCode::OK, "{rolled}");
    assert_eq!(rolled["expiration"]["key"]["date"], "2030-01-25");
    let legs: Vec<_> = rolled["legs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|leg| leg["order"].clone())
        .collect();
    assert_eq!(
        legs,
        [
            json!({"symbol":SYMBOL,"quantity":3,"instruction":"sellToClose"}),
            json!({"symbol":CALENDAR_BACK,"quantity":3,"instruction":"buyToOpen"}),
        ]
    );
    let missing = json!({"positionId":paper.position,"orderId":"ord_missing"});
    assert_eq!(roll(missing).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn positions_are_listed_without_marks_when_quotes_are_slow() {
    let paper = Paper::new().await;
    paper.fill(&ticket()).await;
    let Paper { fixture, app, .. } = paper;
    drop(app);
    fixture.mock.hold_next_quote.store(true, Ordering::SeqCst);
    // A new host has no quote of its own yet.
    let app = fixture.router(&fixture.host().await);
    let started = std::time::Instant::now();
    let listed = ok(&app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(listed[0]["summary"]["entryDebitCents"], 300_000);
    assert_eq!(listed[0]["summary"]["valueCents"], Value::Null);
}
