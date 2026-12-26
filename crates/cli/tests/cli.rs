use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Output, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use flate2::{Compression, write::GzEncoder};
use griddle_api::{API_TOKEN_FILE, routes::*, telemetry_routes};
use serde_json::{Value, json};

struct TestConfig(PathBuf);

impl TestConfig {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("griddle-cli-{}", uuid::Uuid::new_v4()));
        let mut token_path = root.clone();
        token_path.extend(API_TOKEN_FILE.split('\\'));
        std::fs::create_dir_all(token_path.parent().unwrap()).unwrap();
        std::fs::write(token_path, "mock-secret\r\n").unwrap();
        Self(root)
    }

    fn cli(&self, addr: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_griddle"));
        command
            .env("LOCALAPPDATA", &self.0)
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("ALL_PROXY", "http://127.0.0.1:1")
            .env_remove("NO_PROXY")
            .args(["--host", addr])
            .args(args);
        command
    }
}

impl Drop for TestConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Request {
    line: String,
    body: Value,
    accepts_gzip: bool,
    /// The trace ID of its `traceparent`.
    trace: String,
}

fn read_request(socket: &mut TcpStream, addr: &str) -> Request {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut length = 0;
    let mut authenticated = false;
    let mut correct_host = false;
    let mut accepts_gzip = false;
    let mut traces = Vec::new();
    loop {
        let mut header = String::new();
        assert!(reader.read_line(&mut header).unwrap() > 0);
        if header == "\r\n" {
            break;
        }
        let (name, value) = header.trim_end().split_once(':').unwrap();
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "authorization" => authenticated = value == "Bearer mock-secret",
            "host" => correct_host = value == addr,
            "content-length" => length = value.parse().unwrap(),
            "accept-encoding" => accepts_gzip = value.split(',').any(|part| part.trim() == "gzip"),
            "traceparent" => traces.push(value.to_owned()),
            _ => {}
        }
    }
    assert!(authenticated);
    assert!(correct_host);
    let [traceparent] = &traces[..] else {
        panic!("one traceparent, not {traces:?}");
    };
    let parts: Vec<_> = traceparent.split('-').collect();
    let hex = |part: &str, digits| {
        part.len() == digits && part.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    assert!(
        matches!(parts[..], ["00", trace, span, "01"] if hex(trace, 32) && hex(span, 16)),
        "{traceparent}"
    );
    let trace = parts[1].to_owned();
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    Request {
        line: line.trim_end().into(),
        body,
        accepts_gzip,
        trace,
    }
}

fn mock_server(
    status: &'static str,
    headers: String,
    response: impl Into<Vec<u8>>,
) -> (String, JoinHandle<Request>) {
    let response = response.into();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    listener.set_nonblocking(true).unwrap();
    let server_addr = addr.clone();
    let task = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("mock did not receive a request: {err}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let request = read_request(&mut socket, &server_addr);
        write!(
            socket,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            response.len()
        )
        .unwrap();
        socket.write_all(&response).unwrap();
        request
    });
    (addr, task)
}

/// Answers one request with each response, in order.
fn mock_answers(responses: Vec<Value>) -> (String, JoinHandle<Vec<Request>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let server_addr = addr.clone();
    let task = thread::spawn(move || {
        responses
            .into_iter()
            .map(|response| {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let request = read_request(&mut socket, &server_addr);
                let body = response.to_string();
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                request
            })
            .collect()
    });
    (addr, task)
}

fn run(config: &TestConfig, args: &[&str], response: Value) -> (Output, Request) {
    let (addr, server) = mock_server("200 OK", String::new(), response.to_string());
    let output = config.cli(&addr, args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (output, server.join().unwrap())
}

fn json_line(output: &[u8]) -> Value {
    assert_eq!(output.split(|byte| *byte == b'\n').count(), 2);
    serde_json::from_slice(output).unwrap()
}

#[test]
fn decodes_gzip_json_for_successes_and_api_errors() {
    let config = TestConfig::new();
    for (status, body, exit) in [
        (
            "200 OK",
            json!({"auth":{"state":"authorized"},"stream":{"state":"connected"}}),
            0,
        ),
        (
            "503 Service Unavailable",
            json!({"code":"brokerUnavailable","message":"No quotes available"}),
            5,
        ),
    ] {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        serde_json::to_writer(&mut encoder, &body).unwrap();
        let (addr, server) = mock_server(
            status,
            "Content-Encoding: gzip\r\n".into(),
            encoder.finish().unwrap(),
        );
        let output = config.cli(&addr, &["health"]).output().unwrap();
        let request = server.join().unwrap();
        assert!(request.accepts_gzip);
        assert_eq!(output.status.code(), Some(exit));
        if exit == 0 {
            assert_eq!(json_line(&output.stdout), body);
        } else {
            assert!(output.stdout.is_empty());
            let error = json_line(&output.stderr);
            assert_eq!(error["status"], 503);
            assert_eq!(error["code"], body["code"]);
            assert_eq!(error["message"], body["message"]);
        }
    }
}

fn ticket() -> Value {
    json!({
        "symbol": "$SPX",
        "legs": [{"symbol": "SPXW  270115P06900000", "quantity": 1, "instruction": "buyToOpen"}],
        "quantity": 1,
        "limit": {"effect": "debit", "price": 10000},
        "timeInForce": "day"
    })
}

#[test]
fn routes_and_query_parameters_match_the_contract() {
    let config = TestConfig::new();
    let reads = [
        (vec!["health"], HEALTH.to_owned()),
        (
            vec!["expirations", "$SPX"],
            format!("{EXPIRATIONS}?symbol=%24SPX"),
        ),
        (
            vec!["quotes", "$SPX", "SPXW  270115P06900000"],
            format!("{QUOTES}?symbols=%24SPX%2CSPXW++270115P06900000"),
        ),
        (vec!["orders", "open"], OPEN_ORDERS.to_owned()),
        (
            vec![
                "orders",
                "history",
                "--from-entered-at",
                "1000",
                "--limit",
                "5",
            ],
            format!("{ORDER_HISTORY}?fromEnteredAt=1000&limit=5"),
        ),
        (vec!["positions"], POSITIONS.to_owned()),
        (vec!["strategy-groups"], STRATEGY_GROUPS.to_owned()),
    ];
    for (args, target) in reads {
        let expected = json!({"value": "mock"});
        let (output, request) = run(&config, &args, expected.clone());
        assert_eq!(json_line(&output.stdout), expected);
        assert_eq!(request.line, format!("GET {target} HTTP/1.1"));
    }

    let writes = [
        (
            vec![
                "strategy-groups",
                "create",
                "--name",
                "Spread",
                "--position-id",
                "a",
                "--position-id",
                "b",
            ],
            STRATEGY_GROUPS,
            json!({"name": "Spread", "positionIds": ["a", "b"]}),
        ),
        (
            vec![
                "strategy-groups",
                "rename",
                "--name",
                "Spread",
                "--group-id",
                "g1",
            ],
            RENAME_STRATEGY_GROUP,
            json!({"groupId": "g1", "name": "Spread"}),
        ),
    ];
    for (args, route, body) in writes {
        let (_, request) = run(&config, &args, json!({}));
        assert_eq!(request.line, format!("POST {route} HTTP/1.1"));
        assert_eq!(request.body, body);
    }
    let (addr, server) = mock_server("204 No Content", String::new(), String::new());
    let output = config
        .cli(&addr, &["strategy-groups", "ungroup", "--group-id", "g1"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(json_line(&output.stdout), Value::Null);
    let request = server.join().unwrap();
    assert_eq!(request.line, format!("POST {UNGROUP_STRATEGY} HTTP/1.1"));
    assert_eq!(request.body, json!({"groupId": "g1"}));
}

#[test]
fn preview_and_analyze_forward_padded_and_compact_legs() {
    let config = TestConfig::new();
    let (_, request) = run(
        &config,
        &[
            "order",
            "preview",
            "--symbol",
            "$SPX",
            "--leg",
            "buyToOpen,1,SPXW  270115P06900000",
            "--leg",
            "sellToOpen,2,SPXW270115P06800000",
            "--limit-effect",
            "debit",
            "--limit-price",
            "10000",
        ],
        json!({}),
    );
    assert_eq!(request.line, "POST /v1/trades/preview HTTP/1.1");
    let mut expected = ticket();
    expected["legs"].as_array_mut().unwrap().push(json!({
        "symbol": "SPXW270115P06800000", "quantity": 2, "instruction": "sellToOpen"
    }));
    let paper = json!({"mode":"paper","role":null,"positionId":null,"strategyId":null});
    assert_eq!(request.body, json!({"ticket": expected, "trade": paper}));

    let path = config.0.join("ticket.json");
    let mut disk_ticket = ticket();
    disk_ticket["timeInForce"] = json!("gtc");
    std::fs::write(&path, disk_ticket.to_string()).unwrap();
    let (_, request) = run(
        &config,
        &["order", "preview", "--ticket", path.to_str().unwrap()],
        json!({}),
    );
    assert_eq!(request.body, json!({"ticket": disk_ticket, "trade": paper}));

    let mut stop_ticket = disk_ticket;
    stop_ticket["execution"] = json!("stop");
    stop_ticket["limit"] = Value::Null;
    stop_ticket["stopPrice"] = json!(75_000);
    stop_ticket["legs"][0]["instruction"] = json!("sellToClose");
    std::fs::write(&path, stop_ticket.to_string()).unwrap();
    let (_, request) = run(
        &config,
        &[
            "order",
            "preview",
            "--ticket",
            path.to_str().unwrap(),
            "--mode",
            "live",
            "--position-id",
            "pos_live",
        ],
        json!({}),
    );
    assert_eq!(
        request.body,
        json!({"ticket":stop_ticket,"trade":{"mode":"live","role":null,"positionId":"pos_live","strategyId":null}})
    );

    let (addr, server) = mock_server("200 OK", String::new(), "{}");
    let mut child = config
        .cli(
            &addr,
            &[
                "analyze",
                "--ticket",
                "-",
                "--valuation-at",
                "1000",
                "--iv-multiplier",
                "1.5",
                "--spot-low",
                "68000000",
                "--spot-high",
                "70000000",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    write!(child.stdin.take().unwrap(), "{}", ticket()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let request = server.join().unwrap();
    assert_eq!(request.line, format!("POST {ANALYZE} HTTP/1.1"));
    assert_eq!(
        request.body,
        json!({
            "symbol": "$SPX", "legs": ticket()["legs"], "quantity": 1, "limit": ticket()["limit"],
            "valuationAt": 1000, "ivMultiplier": 1.5, "range": {"low": 68000000, "high": 70000000},
        })
    );
}

/// Two spreads opened by one order, and one contract more by another.
fn position() -> Value {
    let long = "SPXW  270115P06900000";
    let short = "SPXW  270115P06800000";
    let close = |symbol: &str, quantity: u32, instruction: &str| json!({"symbol": symbol, "quantity": quantity, "instruction": instruction});
    let order = |id: &str, legs: Value| {
        json!({"role": "opening", "closingLegs": legs, "order": {
            "orderId": id, "ticket": ticket(), "submissionState": "accepted", "fills": []
        }})
    };
    let held = |symbol: &str, quantity: i64, leg: Value| json!({"symbol": symbol, "quantity": quantity, "expired": false, "closingLeg": leg});
    json!({
        "positionId": "pos-1", "name": "Hedge", "symbol": "$SPX", "mode": "live",
        "createdAt": 0, "state": "open",
        "summary": {"units": 2, "entryDebitCents": 240000, "openedAt": 1_804_989_600_000_i64},
        "contracts": [
            held(short, -2, close(short, 2, "buyToClose")),
            held(long, 3, close(long, 3, "sellToClose")),
        ],
        "orders": [
            order("ord-1", json!([close(long, 2, "sellToClose"), close(short, 2, "buyToClose")])),
            order("ord-2", json!([close(long, 1, "sellToClose")])),
        ],
        "closingOrders": [[close(short, 2, "buyToClose"), close(long, 3, "sellToClose")]],
    })
}

#[test]
fn a_position_is_analyzed_with_the_legs_of_a_new_order() {
    let config = TestConfig::new();
    let (_, request) = run(
        &config,
        &[
            "tracked-positions",
            "analyze",
            "--position-id",
            "pos-1",
            "--view",
            "combined",
            "--leg",
            "sellToOpen,1,SPXW270115P06700000",
            "--quantity",
            "2",
            "--limit-effect",
            "credit",
            "--limit-price",
            "5000",
            "--range-percent",
            "4",
        ],
        json!({}),
    );
    assert_eq!(request.line, format!("POST {ANALYZE_POSITION} HTTP/1.1"));
    assert_eq!(request.body["positionId"], "pos-1");
    assert_eq!(request.body["view"], "combined");
    assert_eq!(request.body["rangePercent"], 4.0);
    assert_eq!(
        request.body["drafts"][0],
        json!({
            "legs": [{"symbol": "SPXW270115P06700000", "quantity": 1, "instruction": "sellToOpen"}],
            "quantity": 2, "limit": {"effect": "credit", "price": 5000}
        })
    );
    let (_, request) = run(
        &config,
        &["tracked-positions", "analyze", "--position-id", "pos-1"],
        json!({}),
    );
    assert_eq!(request.body["drafts"], json!([]));
}

#[test]
fn a_close_previews_the_hosts_closing_legs_in_the_positions_mode() {
    let config = TestConfig::new();
    let (output, _) = run(
        &config,
        &["tracked-positions", "--format", "table"],
        json!([position()]),
    );
    let table = String::from_utf8(output.stdout).unwrap();
    let row: Vec<_> = table.lines().nth(1).unwrap().split('\t').collect();
    assert_eq!(row[..5], ["pos-1", "Hedge", "$SPX", "live", "open"]);
    assert_eq!(row[7], "240000");
    assert_eq!(row[12], "2027-03-13 21:00 ET");

    let all = json!([
        {"symbol": "SPXW  270115P06800000", "quantity": 2, "instruction": "buyToClose"},
        {"symbol": "SPXW  270115P06900000", "quantity": 3, "instruction": "sellToClose"},
    ]);
    let second =
        json!([{"symbol": "SPXW  270115P06900000", "quantity": 1, "instruction": "sellToClose"}]);
    for (order, legs) in [(None, all), (Some("ord-2"), second)] {
        // The first answer lists positions and the second takes the preview.
        let (addr, server) = mock_answers(vec![json!([position()]), json!({"previewId": "p"})]);
        let mut args = vec![
            "tracked-positions",
            "preview-close",
            "--position-id",
            "pos-1",
            "--limit-effect",
            "credit",
            "--limit-price",
            "10000",
        ];
        args.extend(order.iter().flat_map(|id| ["--order-id", id]));
        let output = config.cli(&addr, &args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let requests = server.join().unwrap();
        assert_eq!(requests[1].line, format!("POST {ORDER_PREVIEW} HTTP/1.1"));
        assert_eq!(requests[1].body["ticket"]["legs"], legs);
        assert_eq!(
            requests[1].body["trade"],
            json!({"mode":"live","role":"closing","positionId":"pos-1","strategyId":null})
        );
    }

    let market = [
        "tracked-positions",
        "preview-close",
        "--position-id",
        "pos-1",
        "--market",
    ];
    let (addr, server) = mock_answers(vec![json!([position()]), json!({"previewId": "p"})]);
    assert!(config.cli(&addr, &market).status().unwrap().success());
    let ticket = &server.join().unwrap()[1].body["ticket"];
    assert_eq!(ticket["execution"], "market");
    assert_eq!(ticket["limit"], Value::Null);
    // Without a price nothing is asked of the host.
    let unpriced = config.cli("127.0.0.1:1", &market[..4]).output().unwrap();
    assert_eq!(unpriced.status.code(), Some(2));

    // Several orders go as a batch, which one limit cannot price.
    let mut wide = position();
    let legs = wide["closingOrders"][0].clone();
    wide["closingOrders"] = json!([[legs[0]], [legs[1]]]);
    let (addr, server) = mock_answers(vec![json!([wide]), json!({"batchId": "b"})]);
    assert!(config.cli(&addr, &market).status().unwrap().success());
    let request = &server.join().unwrap()[1];
    assert_eq!(request.line, format!("POST {BATCH_PREVIEW} HTTP/1.1"));
    assert_eq!(request.body["mode"], "live");
    assert_eq!(request.body["positionId"], "pos-1");
    for (index, ticket) in request.body["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        assert_eq!(ticket["legs"], json!([legs[index]]));
        assert_eq!(ticket["execution"], "market");
    }
    let (addr, server) = mock_answers(vec![json!([wide])]);
    let mut limited = market[..4].to_vec();
    limited.extend(["--limit-effect", "credit", "--limit-price", "10000"]);
    let output = config.cli(&addr, &limited).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("takes 2 orders"));
    server.join().unwrap();

    let mut unknown = position();
    unknown["contracts"] = Value::Null;
    for (listed, args, reason) in [
        (position(), vec!["--position-id", "pos-9"], "no position"),
        (
            position(),
            vec!["--position-id", "pos-1", "--order-id", "ord-9"],
            "no order",
        ),
        (unknown, vec!["--position-id", "pos-1"], "incomplete"),
    ] {
        let (addr, server) = mock_answers(vec![json!([listed])]);
        let mut command = vec!["tracked-positions", "preview-close", "--market"];
        command.extend(args);
        let output = config.cli(&addr, &command).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(reason), "{error}");
        server.join().unwrap();
    }
}

#[test]
fn a_roll_previews_the_legs_the_host_chose() {
    let config = TestConfig::new();
    let leg = |symbol: &str, instruction: &str| {
        let expiration = json!({"key": {"date": "2027-01-15", "root": "SPXW", "settlement": "pm"}});
        json!({
            "contract": {"symbol": symbol, "expiration": expiration, "strike": 69000000, "right": "put"},
            "order": {"symbol": symbol, "quantity": 1, "instruction": instruction}
        })
    };
    let close = leg("SPXW  270115P06900000", "sellToClose");
    let open = leg("SPXW  270122P06900000", "buyToOpen");
    let roll = json!({"expiration": open["contract"]["expiration"], "legs": [close, open]});
    let (addr, server) = mock_answers(vec![json!([position()]), roll, json!({"previewId": "p"})]);
    let args = [
        "tracked-positions",
        "preview-roll",
        "--position-id",
        "pos-1",
        "--order-id",
        "ord-2",
        "--date",
        "2027-01-22",
        "--limit-effect",
        "debit",
        "--limit-price",
        "10000",
    ];
    assert!(config.cli(&addr, &args).status().unwrap().success());
    let requests = server.join().unwrap();
    assert_eq!(requests[1].line, format!("POST {ROLL_POSITION} HTTP/1.1"));
    assert_eq!(
        requests[1].body,
        json!({"positionId": "pos-1", "orderId": "ord-2", "date": "2027-01-22"})
    );
    assert_eq!(
        requests[2].body["ticket"]["legs"],
        json!([close["order"], open["order"]])
    );
    assert_eq!(requests[2].body["trade"]["role"], "adjustment");
}

#[test]
fn chain_keeps_both_rights_at_the_nearest_strike_and_renders_tsv() {
    let config = TestConfig::new();
    let expiration = json!({
        "key": {"date": "2027-01-15", "root": "SPXW", "settlement": "pm"}
    });
    let option = |symbol: &str, strike, right| {
        json!({
            "contract": {"symbol": symbol, "expiration": expiration, "strike": strike, "right": right}
        })
    };
    let (output, request) = run(
        &config,
        &[
            "--format",
            "table",
            "chain",
            "$SPX",
            "--date",
            "2027-01-15",
            "--root",
            "SPXW",
            "--settlement",
            "pm",
            "--near",
            "1",
        ],
        json!({
            "symbol": "$SPX", "expiration": expiration, "capturedAt": 1000,
            "underlyingQuote": {"symbol": "$SPX", "last": 69000000, "feed": "live"},
            "contracts": [
                option("SPXW  270115C06850000", 68500000, "call"),
                option("SPXW  270115P06900000", 69000000, "put"),
                option("SPXW  270115C06900000", 69000000, "call"),
            ],
        }),
    );
    assert_eq!(
        request.line,
        format!(
            "GET {OPTION_CHAIN}?symbol=%24SPX&date=2027-01-15&root=SPXW&settlement=pm HTTP/1.1"
        )
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        concat!(
            "symbol\tstrike\tright\tbid\task\tmark\tdelta\n",
            "SPXW  270115P06900000\t69000000\tput\t\t\t\t\n",
            "SPXW  270115C06900000\t69000000\tcall\t\t\t\t\n",
        )
    );
}

#[test]
fn submit_echoes_generated_key_and_preserves_supplied_key_on_api_error() {
    let config = TestConfig::new();
    let (output, request) = run(
        &config,
        &["order", "submit", "--preview-id", "p1"],
        json!({
            "order": {"orderId": "order-1", "ticket": ticket(), "submissionState": "paper", "fills": []}
        }),
    );
    assert_eq!(request.line, format!("POST {ORDER_SUBMIT} HTTP/1.1"));
    let result = json_line(&output.stdout);
    let key = result["idempotencyKey"].as_str().unwrap();
    assert_eq!(uuid::Uuid::parse_str(key).unwrap().get_version_num(), 4);
    assert_eq!(
        request.body,
        json!({"previewId": "p1", "idempotencyKey": key})
    );

    let (addr, server) = mock_server(
        "409 Conflict",
        String::new(),
        json!({
            "code": "conflict", "message": "Key already used",
        })
        .to_string(),
    );
    let output = config
        .cli(
            &addr,
            &[
                "order",
                "submit",
                "--preview-id",
                "p1",
                "--idempotency-key",
                "saved",
            ],
        )
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(5));
    assert!(output.stdout.is_empty());
    let request = server.join().unwrap();
    assert_eq!(
        json_line(&output.stderr),
        json!({
            "code": "conflict", "message": "Key already used", "status": 409, "idempotencyKey": "saved",
            "traceId": request.trace,
        })
    );
    assert_eq!(
        request.body,
        json!({"previewId": "p1", "idempotencyKey": "saved"})
    );
}

#[test]
fn cancel_reports_the_outcome_in_its_exit_code() {
    let config = TestConfig::new();
    for (state, exit, error) in [
        ("pending", 0, None),
        ("confirmed", 0, None),
        ("unknown", 7, Some("cancellationUnknown")),
        ("rejected", 9, Some("cancellationRejected")),
    ] {
        let response = json!({"cancellationState": state, "order": {
            "orderId":"o1", "ticket":ticket(), "submissionState":"accepted",
            "statusMessage":"Cancellation unavailable", "fills":[]
        }});
        let (addr, server) = mock_server("200 OK", String::new(), response.to_string());
        let output = config
            .cli(&addr, &["order", "cancel", "--order-id", "o1"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(exit), "{state}");
        if let Some(code) = error {
            assert_eq!(json_line(&output.stderr)["code"], code);
            assert!(output.stdout.is_empty());
        } else {
            assert_eq!(json_line(&output.stdout), response);
        }
        let request = server.join().unwrap();
        assert_eq!(request.line, format!("POST {CANCEL_ORDER} HTTP/1.1"));
        assert_eq!(request.body, json!({"orderId": "o1"}));
    }
}

#[test]
fn cancel_reports_host_timeout_and_server_errors_as_unknown() {
    let config = TestConfig::new();
    for (status, code) in [
        ("408 Request Timeout", 408),
        ("503 Service Unavailable", 503),
    ] {
        let (addr, server) = mock_server(status, String::new(), String::new());
        let output = config
            .cli(&addr, &["order", "cancel", "--order-id", "o1"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(7), "{status}");
        let error = json_line(&output.stderr);
        assert_eq!(error["code"], "cancellationUnknown");
        assert_eq!(error["status"], code);
        assert!(output.stdout.is_empty());
        server.join().unwrap();
    }
}

#[test]
fn a_batch_is_read_from_a_file_and_previewed_whole() {
    let config = TestConfig::new();
    let file = config.0.join("tickets.json");
    let path = file.to_str().unwrap();
    std::fs::write(path, json!([ticket(), ticket()]).to_string()).unwrap();
    let (addr, server) = mock_answers(vec![json!({"batchId": "b1"})]);
    let args = [
        "batch",
        "preview",
        "--tickets",
        path,
        "--mode",
        "live",
        "--position-id",
        "pos-1",
    ];
    assert!(config.cli(&addr, &args).status().unwrap().success());
    let request = &server.join().unwrap()[0];
    assert_eq!(request.line, format!("POST {BATCH_PREVIEW} HTTP/1.1"));
    assert_eq!(request.body["tickets"].as_array().unwrap().len(), 2);
    assert_eq!(request.body["mode"], "live");
    assert_eq!(request.body["positionId"], "pos-1");

    for (extra, route) in [
        (vec![], ANALYZE_BATCH),
        (vec!["--position-id", "pos-1"], ANALYZE_POSITION),
    ] {
        let (addr, server) = mock_answers(vec![json!({})]);
        let mut args = vec!["batch", "analyze", "--tickets", path];
        args.extend(extra);
        assert!(config.cli(&addr, &args).status().unwrap().success());
        let request = &server.join().unwrap()[0];
        assert_eq!(request.line, format!("POST {route} HTTP/1.1"));
        assert_eq!(request.body["drafts"].as_array().unwrap().len(), 2);
    }
}

#[test]
fn a_batch_that_stops_part_way_fails_and_says_where() {
    let config = TestConfig::new();
    let sent = |state: &str| {
        json!({"kind":"sent","order":{
            "orderId":"order-1", "ticket":ticket(), "submissionState":state,
            "statusMessage":"Buying power too low", "fills":[]
        }})
    };
    let unsent = json!({"kind":"unsent","reason":"Preview expired"});
    let mut late = sent("accepted");
    late["order"]["status"] = json!("rejected");
    for (orders, exit, says) in [
        (vec![sent("accepted"), sent("accepted")], 0, ""),
        (
            vec![late, unsent.clone()],
            9,
            "Order 1 of 2 was rejected: Buying power too low",
        ),
        (
            vec![sent("accepted"), sent("rejected"), unsent.clone()],
            9,
            "Order 2 of 3 was rejected: Buying power too low",
        ),
        (
            vec![sent("accepted"), unsent.clone()],
            9,
            "Order 2 of 2 was not sent: Preview expired",
        ),
        (vec![sent("unknown"), unsent.clone()], 7, "Order 1 of 2"),
    ] {
        let answer = json!({"positionId":"pos-1","orders":orders});
        let (addr, server) = mock_answers(vec![answer.clone()]);
        let args = [
            "batch",
            "submit",
            "--batch-id",
            "b1",
            "--idempotency-key",
            "keep-this-key",
        ];
        let output = config.cli(&addr, &args).output().unwrap();
        assert_eq!(output.status.code(), Some(exit));
        let shown = if exit == 0 {
            json_line(&output.stdout)
        } else {
            json_line(&output.stderr)
        };
        assert_eq!(shown["idempotencyKey"], "keep-this-key");
        if exit != 0 {
            let message = shown["message"].as_str().unwrap();
            assert!(message.contains(says), "{message}");
            assert_eq!(shown["result"], answer);
        }
        let request = &server.join().unwrap()[0];
        assert_eq!(request.line, format!("POST {BATCH_SUBMIT} HTTP/1.1"));
    }
}

#[test]
fn submit_exits_with_distinct_codes_for_unknown_and_rejected_orders() {
    let config = TestConfig::new();
    for (state, exit, code) in [
        ("unknown", 7, "submissionUnknown"),
        ("rejected", 9, "submissionRejected"),
    ] {
        let (addr, server) = mock_server(
            "200 OK",
            String::new(),
            json!({"order": {
                "orderId":"order-1", "ticket":ticket(), "submissionState":state,
                "statusMessage":"Buying power too low", "fills":[]
            }})
            .to_string(),
        );
        let output = config
            .cli(
                &addr,
                &[
                    "order",
                    "submit",
                    "--preview-id",
                    "p1",
                    "--idempotency-key",
                    "keep-this-key",
                ],
            )
            .output()
            .unwrap();
        server.join().unwrap();
        assert_eq!(output.status.code(), Some(exit));
        assert!(output.stdout.is_empty());
        let error = json_line(&output.stderr);
        assert_eq!(error["code"], code);
        assert_eq!(error["idempotencyKey"], "keep-this-key");
        if state == "rejected" {
            assert_eq!(error["message"], "Buying power too low");
        }
    }
}

#[test]
fn rejects_non_loopback_and_does_not_follow_redirects() {
    let config = TestConfig::new();
    for addr in [
        "192.0.2.1:17345",
        "localhost:17345",
        "127.0.0.1:0",
        "[::ffff:127.0.0.1]:17345",
    ] {
        let output = config.cli(addr, &["health"]).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(json_line(&output.stderr)["code"], "invalidInput");
    }
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    let (addr, server) = mock_server(
        "307 Temporary Redirect",
        format!(
            "Location: http://{}/redirected\r\n",
            target.local_addr().unwrap()
        ),
        String::new(),
    );
    let output = config.cli(&addr, &["health"]).output().unwrap();
    assert_eq!(output.status.code(), Some(6));
    assert_eq!(json_line(&output.stderr)["status"], 307);
    server.join().unwrap();
    target.set_nonblocking(true).unwrap();
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn open_mints_a_login_code_and_prints_the_web_address() {
    let config = TestConfig::new();
    let response = json!({"code": "abc123", "expiresAt": 1000});
    let (output, request) = run(&config, &["open", "--print-url"], response);
    assert_eq!(request.line, format!("POST {LOGIN_CODE} HTTP/1.1"));
    let url = json_line(&output.stdout)["url"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    assert!(url.ends_with("/#code=abc123"), "{url}");

    // A code that could change the meaning of a command line is refused.
    let response = json!({"code": "a b&c", "expiresAt": 1000}).to_string();
    let (addr, server) = mock_server("200 OK", String::new(), response);
    let output = config
        .cli(&addr, &["open", "--print-url"])
        .output()
        .unwrap();
    server.join().unwrap();
    assert_eq!(output.status.code(), Some(6));
    assert!(output.stdout.is_empty());
}

const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

#[test]
fn telemetry_commands_match_the_contract() {
    let config = TestConfig::new();
    let cases = [
        (vec!["status"], format!("GET {}", telemetry_routes::STATUS)),
        (
            vec![
                "logs",
                "--level",
                "warning",
                "--from",
                "1000",
                "--to",
                "2000",
                "--event",
                "job.failed",
                "--attribute",
                "griddle.job.name=tokenRefresh",
                "--limit",
                "5",
                "--before",
                "9",
            ],
            format!(
                "GET {}?from=1000&to=2000&level=warning&event=job.failed\
                 &attribute=griddle.job.name%3DtokenRefresh&before=9&limit=5",
                telemetry_routes::LOGS
            ),
        ),
        (
            vec!["logs", "--trace-id", TRACE],
            format!("GET {}?traceId={TRACE}", telemetry_routes::LOGS),
        ),
        (
            vec!["traces", "--name", "job.run", "--errors", "--min-ms", "250"],
            format!(
                "GET {}?name=job.run&errorsOnly=true&minDurationMs=250",
                telemetry_routes::TRACES
            ),
        ),
        (
            vec!["trace", TRACE],
            format!("GET {}?traceId={TRACE}", telemetry_routes::TRACE),
        ),
        (
            vec!["metrics", "griddle.events", "--points", "--limit", "500"],
            format!(
                "GET {}?name=griddle.events&points=true&limit=500",
                telemetry_routes::METRICS
            ),
        ),
    ];
    for (mut args, target) in cases {
        args.insert(0, "telemetry");
        let expected = json!({"logs": [], "traces": [], "series": []});
        let (output, request) = run(&config, &args, expected.clone());
        assert_eq!(json_line(&output.stdout), expected);
        assert_eq!(request.line, format!("{target} HTTP/1.1"));
        // Reading a trace does not join it.
        if args[1] == "trace" {
            assert_ne!(request.trace, TRACE);
        }
    }

    let (_, request) = run(
        &config,
        &["telemetry", "level", "verbose", "--minutes", "5"],
        json!({"level": "verbose"}),
    );
    assert_eq!(
        request.line,
        format!("POST {} HTTP/1.1", telemetry_routes::LEVEL)
    );
    assert_eq!(request.body, json!({"level": "verbose", "minutes": 5}));

    // A window measured back from now.
    let before = chrono::Utc::now().timestamp_millis() - 7_200_000;
    let (_, request) = run(
        &config,
        &["telemetry", "traces", "--since", "2h"],
        json!({"traces": []}),
    );
    let after = chrono::Utc::now().timestamp_millis() - 7_200_000;
    let (_, from) = request.line.split_once("?from=").unwrap();
    let from: i64 = from.split_once(' ').unwrap().0.parse().unwrap();
    assert!((before..=after).contains(&from), "{}", request.line);

    let table = json!({"logs": [{
        "loggedAt": 1_804_989_600_123_i64, "level": "warning", "event": "job.failed",
        "body": "A job failed", "traceId": TRACE, "attributes": {"griddle.count": 1}
    }]});
    let (output, _) = run(&config, &["--format", "table", "telemetry", "logs"], table);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "loggedAt\tlevel\tevent\tbody\ttraceId\tattributes\n\
             2027-03-13 21:00:00.123 ET\twarning\tjob.failed\tA job failed\t{TRACE}\t\
             {{\"griddle.count\":1}}\n"
        )
    );
}

#[test]
fn a_command_names_one_trace_and_reports_it_when_it_fails() {
    let config = TestConfig::new();
    let failure = |args: &[&str]| {
        let refused = json!({"code": "notFound", "message": "Route not found"});
        let (addr, server) = mock_server("404 Not Found", String::new(), refused.to_string());
        let output = config.cli(&addr, args).output().unwrap();
        assert_eq!(output.status.code(), Some(5));
        (json_line(&output.stderr), server.join().unwrap())
    };
    let (error, first) = failure(&["health"]);
    assert_eq!(error["traceId"], first.trace);
    let (error, second) = failure(&["health"]);
    assert_eq!(error["traceId"], second.trace);
    assert_ne!(first.trace, second.trace);

    // An agent groups commands under an ID of its own.
    let chosen = TRACE.to_uppercase();
    let (error, request) = failure(&["health", "--trace-id", &chosen]);
    assert_eq!(request.trace, TRACE);
    assert_eq!(error["traceId"], TRACE);
    let (output, request) = run(&config, &["--trace-id", TRACE, "positions"], json!({}));
    assert_eq!(request.trace, TRACE);
    assert_eq!(json_line(&output.stdout), json!({}));

    for refused in ["0".repeat(32), "4bf9".into()] {
        let output = config
            .cli("127.0.0.1:9", &["health", "--trace-id", &refused])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{refused}");
        assert_eq!(json_line(&output.stderr).get("traceId"), None);
    }
}

#[test]
fn a_telemetry_command_names_the_way_to_read_without_a_host() {
    let config = TestConfig::new();
    // Nothing listens here once the listener is gone.
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .to_string();
    for (args, hint) in [
        (vec!["status"], r#"griddle-host --telemetry "status""#),
        (
            vec!["logs", "--level", "warning"],
            r#"griddle-host --telemetry "logs?level=warning""#,
        ),
        (vec!["level", "verbose"], "griddle-host --telemetry-level"),
    ] {
        let output = config
            .cli(&addr, &["telemetry"])
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(4), "{args:?}");
        let error = json_line(&output.stderr);
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(hint), "{message}");
        assert!(error["traceId"].is_string(), "{error}");
    }
    let output = config.cli(&addr, &["health"]).output().unwrap();
    let message = json_line(&output.stderr)["message"].clone();
    assert_eq!(message, "could not reach the Griddle host");
}
