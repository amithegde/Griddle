use std::{net::SocketAddr, path::PathBuf, time::Duration};

use griddle_api::{
    API_TOKEN_FILE, ApiError, BatchOrder, CancelOrderRequest, CancelOrderResponse,
    CancellationState, OrderStatus, OrderSummary, SubmissionState, SubmitBatchRequest,
    SubmitBatchResponse, SubmitOrderRequest, SubmitOrderResponse,
    routes::{BATCH_PREVIEW, BATCH_SUBMIT},
    telemetry_routes,
};
use reqwest::{Client, RequestBuilder, StatusCode, Url, header::HeaderValue};
use serde::Serialize;
use serde_json::Value;

use crate::Failure;

/// The host works through a batch order by order, and Schwab may take its time
/// over each of the eight.
const BATCH_TIMEOUT: Duration = Duration::from_secs(180);

fn rejected(message: String) -> Failure {
    Failure::new(9, "submissionRejected", message)
}

pub struct Host {
    client: Client,
    base: String,
    authorization: HeaderValue,
    /// Every request of one command carries it.
    trace_id: String,
}

impl Host {
    pub fn from_config(addr: &str) -> Result<Self, Failure> {
        let addr = addr
            .parse::<SocketAddr>()
            .ok()
            .filter(|addr| addr.ip().is_loopback() && addr.port() != 0)
            .ok_or_else(|| {
                Failure::input("--host requires a numeric loopback IP and nonzero port")
            })?;
        let mut path = std::env::var_os("LOCALAPPDATA")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| Failure::config("LOCALAPPDATA is not set"))?;
        path.extend(API_TOKEN_FILE.split('\\'));
        let token = std::fs::read_to_string(path)
            .map_err(|_| Failure::config("could not read the Griddle API token file"))?;
        Self::new(addr, token.trim(), Duration::from_secs(15))
    }

    fn new(addr: SocketAddr, token: &str, timeout: Duration) -> Result<Self, Failure> {
        if token.is_empty() || token.bytes().any(|byte| !byte.is_ascii_graphic()) {
            return Err(Failure::config("the Griddle API token is invalid"));
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| Failure::config("the Griddle API token is invalid"))?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(timeout)
            .build()
            .map_err(|_| Failure::config("could not initialize the HTTP client"))?;
        Ok(Self {
            client,
            base: format!("http://{addr}"),
            authorization,
            trace_id: uuid::Uuid::new_v4().simple().to_string(),
        })
    }

    /// Joins the trace `id`, if one was chosen.
    pub fn traced(mut self, id: Option<String>) -> Self {
        if let Some(id) = id {
            self.trace_id = id;
        }
        self
    }

    pub fn trace_id(&self) -> &str {
        &self.trace_id
    }

    /// The web app address with a login code in the fragment, which is never sent.
    pub fn web_url(&self, code: &str) -> String {
        format!("{}/#code={code}", self.base)
    }

    pub async fn get(&self, route: &str, query: &impl Serialize) -> Result<Value, Failure> {
        let request = self
            .client
            .get(format!("{}{route}", self.base))
            .query(query);
        self.send(request, false, None).await
    }

    fn posting(&self, route: &str, body: &impl Serialize) -> RequestBuilder {
        let request = self.client.post(format!("{}{route}", self.base)).json(body);
        match route {
            BATCH_PREVIEW | BATCH_SUBMIT => request.timeout(BATCH_TIMEOUT),
            _ => request,
        }
    }

    pub async fn post(&self, route: &str, body: &impl Serialize) -> Result<Value, Failure> {
        let request = self.posting(route, body);
        self.send(
            request,
            route == griddle_api::routes::UNGROUP_STRATEGY,
            None,
        )
        .await
    }

    pub async fn submit(&self, body: &SubmitOrderRequest) -> Result<Value, Failure> {
        let route = griddle_api::routes::ORDER_SUBMIT;
        self.submit_once(route, body, &body.idempotency_key, |value| {
            let response: SubmitOrderResponse =
                serde_json::from_value(value).map_err(|_| Failure::unknown())?;
            match response.order.submission_state {
                SubmissionState::Unknown => Err(Failure::unknown()),
                SubmissionState::Rejected => Err(rejected(
                    response
                        .order
                        .status_message
                        .unwrap_or_else(|| "The order was rejected".into()),
                )),
                _ => Ok(()),
            }
        })
        .await
    }

    /// Fails unless every order of the batch was taken. The failure says how far
    /// it got, and carries the host's answer.
    pub async fn submit_batch(&self, body: &SubmitBatchRequest) -> Result<Value, Failure> {
        self.submit_once(BATCH_SUBMIT, body, &body.idempotency_key, |value| {
            let response: SubmitBatchResponse =
                serde_json::from_value(value.clone()).map_err(|_| Failure::unknown())?;
            // Schwab can accept an order and refuse it right after.
            let refused = |order: &OrderSummary| {
                order.submission_state == SubmissionState::Rejected
                    || order.status == Some(OrderStatus::Rejected)
            };
            let stopped = response.orders.iter().position(|each| match each {
                BatchOrder::Sent { order } => {
                    refused(order)
                        || !matches!(
                            order.submission_state,
                            SubmissionState::Accepted | SubmissionState::Paper
                        )
                }
                BatchOrder::Unsent { .. } => true,
            });
            let Some(index) = stopped else {
                return Ok(());
            };
            let place = format!("Order {} of {}", index + 1, response.orders.len());
            let position = format!(
                "The result has every order. See position {}.",
                response.position_id
            );
            let failure = match &response.orders[index] {
                BatchOrder::Unsent { reason } => {
                    rejected(format!("{place} was not sent: {reason}. {position}"))
                }
                BatchOrder::Sent { order } if refused(order) => {
                    let reason = order.status_message.as_deref().unwrap_or("no reason given");
                    rejected(format!("{place} was rejected: {reason}. {position}"))
                }
                BatchOrder::Sent { .. } => {
                    let mut failure = Failure::unknown();
                    failure.message = format!("{place}: {} {position}", failure.message);
                    failure
                }
            };
            Err(Failure {
                result: Some(Box::new(value)),
                ..failure
            })
        })
        .await
    }

    /// Posts a submission and `check`s its answer. The key stays with either
    /// result, so that the caller can ask again without sending twice.
    async fn submit_once(
        &self,
        route: &str,
        body: &impl serde::Serialize,
        key: &str,
        check: impl FnOnce(Value) -> Result<(), Failure>,
    ) -> Result<Value, Failure> {
        let result = self
            .send(self.posting(route, body), false, Some(Failure::unknown))
            .await
            .and_then(|value| check(value.clone()).map(|()| value));
        match result {
            Ok(mut value) => {
                value["idempotencyKey"] = Value::String(key.to_owned());
                Ok(value)
            }
            Err(mut error) => {
                error.idempotency_key = Some(key.to_owned());
                Err(error)
            }
        }
    }

    pub async fn cancel(&self, body: &CancelOrderRequest) -> Result<Value, Failure> {
        let request = self
            .client
            .post(format!(
                "{}{}",
                self.base,
                griddle_api::routes::CANCEL_ORDER
            ))
            .json(body);
        let value = self
            .send(request, false, Some(Failure::cancellation_unknown))
            .await?;
        let response = serde_json::from_value::<CancelOrderResponse>(value.clone())
            .map_err(|_| Failure::cancellation_unknown())?;
        match response.cancellation_state {
            CancellationState::Unknown => Err(Failure::cancellation_unknown()),
            CancellationState::Rejected => Err(Failure::new(
                9,
                "cancellationRejected",
                response
                    .order
                    .status_message
                    .unwrap_or_else(|| "The cancellation was rejected".into()),
            )),
            CancellationState::Pending | CancellationState::Confirmed => Ok(value),
        }
    }

    async fn send(
        &self,
        request: RequestBuilder,
        allow_empty: bool,
        unknown_outcome: Option<fn() -> Failure>,
    ) -> Result<Value, Failure> {
        // The caller's span: any ID will do, the host starts its own.
        let span = &uuid::Uuid::new_v4().simple().to_string()[..16];
        let request = request
            .header(reqwest::header::AUTHORIZATION, self.authorization.clone())
            .header("traceparent", format!("00-{}-{span}-01", self.trace_id))
            .build()
            .map_err(|_| Failure::input("could not encode the HTTP request"))?;
        let url = request.url().clone();
        let response = self.client.execute(request).await.map_err(|err| {
            if let Some(unknown) = unknown_outcome
                && (err.is_timeout() || !err.is_connect())
            {
                unknown()
            } else {
                Failure::transport(unreachable(&url))
            }
        })?;
        let status = response.status();
        let body = response.bytes().await.map_err(|_| {
            if let Some(unknown) = unknown_outcome {
                unknown().with_status(status)
            } else {
                Failure::transport("could not read the Griddle host response").with_status(status)
            }
        })?;
        if !status.is_success() {
            if let Some(unknown) = unknown_outcome
                && (status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT)
            {
                return Err(unknown().with_status(status));
            }
            return Err(match serde_json::from_slice::<ApiError>(&body) {
                Ok(error) => Failure::rejected(error),
                Err(_) => Failure::protocol("host returned an error outside the API contract"),
            }
            .with_status(status));
        }
        if allow_empty && body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&body).map_err(|_| {
            if let Some(unknown) = unknown_outcome {
                unknown()
            } else {
                Failure::protocol("host returned invalid JSON")
            }
            .with_status(status)
        })
    }
}

/// Says that the host cannot be reached and, for its telemetry, how to read
/// that without it.
fn unreachable(url: &Url) -> String {
    const UNREACHABLE: &str = "could not reach the Griddle host";
    let Some(route) = url.path().strip_prefix(telemetry_routes::STATUS) else {
        return UNREACHABLE.into();
    };
    if url.path() == telemetry_routes::LEVEL {
        return format!("{UNREACHABLE}; start it with griddle-host --telemetry-level LEVEL");
    }
    let route = match route.trim_start_matches('/') {
        "" => "status",
        route => route,
    };
    let query = url
        .query()
        .map_or_else(String::new, |query| format!("?{query}"));
    format!(
        "{UNREACHABLE}; read what it recorded with: griddle-host --telemetry \"{route}{query}\""
    )
}

#[cfg(test)]
mod tests {
    use std::{io::Read, net::TcpListener, sync::mpsc, thread::JoinHandle};

    use super::*;

    fn timeout_host() -> (Host, mpsc::Sender<()>, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let host = Host::new(
            listener.local_addr().unwrap(),
            "test-token",
            Duration::from_secs(1),
        )
        .unwrap();
        let (release, hold) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            assert!(socket.read(&mut request).unwrap() > 0);
            let _ = hold.recv_timeout(Duration::from_secs(3));
        });
        (host, release, server)
    }

    #[tokio::test]
    async fn submit_timeout_reports_unknown_with_the_original_key() {
        let (host, release, server) = timeout_host();
        let error = host
            .submit(&SubmitOrderRequest {
                preview_id: "preview".into(),
                idempotency_key: "keep-this-key".into(),
            })
            .await
            .unwrap_err();
        release.send(()).unwrap();
        server.join().unwrap();
        assert_eq!(error.exit, 7);
        assert_eq!(error.idempotency_key.as_deref(), Some("keep-this-key"));
        assert!(error.message.contains("outcome is unknown"));
        assert!(error.message.contains("check orders"));
    }

    #[tokio::test]
    async fn cancel_timeout_reports_an_unknown_cancellation() {
        let (host, release, server) = timeout_host();
        let error = host
            .cancel(&CancelOrderRequest {
                order_id: "o1".into(),
            })
            .await
            .unwrap_err();
        release.send(()).unwrap();
        server.join().unwrap();
        assert_eq!(error.exit, 7);
        assert!(error.message.contains("Cancel outcome is unknown"));
    }
}
