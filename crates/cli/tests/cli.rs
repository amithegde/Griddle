use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Command, Output, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use griddle_api::{API_TOKEN_FILE, routes::*};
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
}

fn read_request(socket: &mut TcpStream, addr: &str) -> Request {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut length = 0;
    let mut authenticated = false;
    let mut correct_host = false;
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
            _ => {}
        }
    }
    assert!(authenticated);
    assert!(correct_host);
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
    }
}

fn mock_server(
    status: &'static str,
    headers: String,
    response: String,
) -> (String, JoinHandle<Request>) {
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
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{response}",
            response.len()
        )
        .unwrap();
        request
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
    assert_eq!(request.line, format!("POST {ORDER_PREVIEW} HTTP/1.1"));
    let mut expected = ticket();
    expected["legs"].as_array_mut().unwrap().push(json!({
        "symbol": "SPXW270115P06800000", "quantity": 2, "instruction": "sellToOpen"
    }));
    assert_eq!(request.body, json!({"ticket": expected}));

    let path = config.0.join("ticket.json");
    let mut disk_ticket = ticket();
    disk_ticket["timeInForce"] = json!("gtc");
    std::fs::write(&path, disk_ticket.to_string()).unwrap();
    let (_, request) = run(
        &config,
        &["order", "preview", "--ticket", path.to_str().unwrap()],
        json!({}),
    );
    assert_eq!(request.body, json!({"ticket": disk_ticket}));

    let (addr, server) = mock_server("200 OK", String::new(), "{}".into());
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
            "order": {"orderId": "order-1", "ticket": ticket(), "submissionState": "dryRun", "fills": []}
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
    assert_eq!(
        json_line(&output.stderr),
        json!({
            "code": "conflict", "message": "Key already used", "status": 409, "idempotencyKey": "saved",
        })
    );
    assert_eq!(
        server.join().unwrap().body,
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
