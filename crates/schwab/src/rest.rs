use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use chrono_tz::America::New_York;
use reqwest::{Method, Response, StatusCode, header::LOCATION};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, Semaphore},
    time::{Instant, sleep, sleep_until, timeout},
};
use tracing::{Instrument, Span, field::Empty};
use url::Url;

use crate::{
    auth::{Auth, REQUEST_TIMEOUT, bounded_body, error_body, retry_after, transport},
    types::option_wire_parts,
    *,
};

const BODY_LIMIT: usize = 32 * 1024 * 1024;
const OPERATION_WAIT: Duration = Duration::from_secs(5);
type HoursCache = HashMap<(NaiveDate, Vec<String>), (Instant, Result<Markets, Error>)>;

#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Set both bases to loopback HTTP URLs for mock integration tests.
    pub rest_base: Url,
    pub oauth_base: Url,
    pub market_read_concurrency: usize,
    pub trading_read_concurrency: usize,
    pub mutations_per_account_per_minute: usize,
}

impl Default for ClientConfig {
    fn default() -> Self {
        let base = Url::parse("https://api.schwabapi.com/").expect("valid built-in Schwab URL");
        Self {
            rest_base: base.clone(),
            oauth_base: base,
            market_read_concurrency: 8,
            trading_read_concurrency: 4,
            mutations_per_account_per_minute: 60,
        }
    }
}

#[derive(Clone)]
pub struct SchwabClient(Arc<Inner>);

struct Inner {
    base: Url,
    auth: Auth,
    http: reqwest::Client,
    market: Semaphore,
    trading: Semaphore,
    mutation_inflight: Semaphore,
    mutation_limit: usize,
    mutations: Mutex<HashMap<String, VecDeque<Instant>>>,
    next_chain: Mutex<Instant>,
    chain_requests: Semaphore,
    expirations: Mutex<HashMap<String, (NaiveDate, Vec<Expiration>)>>,
    hours: Mutex<HoursCache>,
    pub(crate) stream_running: Arc<Semaphore>,
    loopback: bool,
}

#[derive(Clone, Copy)]
enum ReadKind {
    Market,
    Trading,
    Chain,
}

enum Reply {
    Body(Vec<u8>),
    Mutation {
        status: StatusCode,
        location: Option<String>,
    },
    Failure {
        status: StatusCode,
        retry_after: Option<Duration>,
        message: Option<String>,
    },
}

impl SchwabClient {
    pub fn new(store: Arc<dyn TokenStore>) -> Result<Self, Error> {
        Self::with_config(store, ClientConfig::default())
    }

    pub fn with_config(store: Arc<dyn TokenStore>, config: ClientConfig) -> Result<Self, Error> {
        let base = checked_base(config.rest_base)?;
        let oauth = checked_base(config.oauth_base)?;
        if config.market_read_concurrency == 0
            || config.trading_read_concurrency == 0
            || config.market_read_concurrency > Semaphore::MAX_PERMITS
            || config.trading_read_concurrency > Semaphore::MAX_PERMITS
            || config.mutations_per_account_per_minute == 0
        {
            return Err(Error::InvalidInput("invalid rate budget"));
        }
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(REQUEST_TIMEOUT);
        let loopback = is_loopback(&base);
        if loopback || is_loopback(&oauth) {
            builder = builder.no_proxy();
        }
        let http = builder.build().map_err(|_| Error::Transport)?;
        Ok(Self(Arc::new(Inner {
            base,
            auth: Auth::new(store, oauth, http.clone()),
            http,
            market: Semaphore::new(config.market_read_concurrency),
            trading: Semaphore::new(config.trading_read_concurrency),
            mutation_inflight: Semaphore::new(8),
            mutation_limit: config.mutations_per_account_per_minute,
            mutations: Mutex::new(HashMap::new()),
            next_chain: Mutex::new(Instant::now()),
            chain_requests: Semaphore::new(1),
            expirations: Mutex::new(HashMap::new()),
            hours: Mutex::new(HashMap::new()),
            stream_running: Arc::new(Semaphore::new(1)),
            loopback,
        })))
    }

    pub async fn auth_status(&self) -> Result<AuthStatus, Error> {
        self.0.auth.status().await
    }

    /// Renews the grant with `app` at once. Success proves Schwab accepts the
    /// credentials; the caller then decides where they are kept.
    pub async fn renew(&self, app: &AppCredentials) -> Result<(), Error> {
        self.0.auth.renew(app).await
    }

    /// Refreshes once the access token is within `margin` of expiry, so that no
    /// request has to wait for it. Success and doing nothing are both `Ok`.
    pub async fn refresh_ahead(&self, margin: Duration) -> Result<(), Error> {
        self.0.auth.refresh_ahead(margin).await
    }

    pub fn begin_authorization(&self, registered_callback: &str) -> Result<Authorization, Error> {
        self.0.auth.begin(registered_callback)
    }

    pub async fn complete_authorization(
        &self,
        pending: Authorization,
        callback: &str,
    ) -> Result<(), Error> {
        self.0.auth.complete(pending, callback).await
    }

    pub async fn account_numbers(&self) -> Result<Vec<AccountNumber>, Error> {
        let ids: Vec<AccountNumber> = self
            .get(
                self.endpoint("trader/v1/accounts/accountNumbers")?,
                ReadKind::Trading,
            )
            .await?;
        for id in &ids {
            if !valid_path_id(&id.hash_value) || id.account_number.is_empty() {
                return Err(malformed("invalid account number mapping"));
            }
        }
        Ok(ids)
    }

    pub async fn accounts(&self, include_positions: bool) -> Result<Vec<Account>, Error> {
        self.get(
            position_fields(self.endpoint("trader/v1/accounts")?, include_positions),
            ReadKind::Trading,
        )
        .await
    }

    pub async fn account(
        &self,
        account_hash: &str,
        include_positions: bool,
    ) -> Result<Account, Error> {
        self.get(
            position_fields(self.account_endpoint(account_hash, "")?, include_positions),
            ReadKind::Trading,
        )
        .await
    }

    pub async fn positions(&self, account_hash: &str) -> Result<Vec<Position>, Error> {
        Ok(self
            .account(account_hash, true)
            .await?
            .securities_account
            .positions
            .unwrap_or_default())
    }

    /// Map keys are uppercase, case-insensitive broker identifiers.
    pub async fn quotes(&self, query: QuoteQuery<'_>) -> Result<BTreeMap<String, Quote>, Error> {
        if query.symbols.is_empty()
            || query
                .symbols
                .iter()
                .any(|symbol| !valid_symbol(symbol) || symbol.contains(','))
            || query
                .fields
                .iter()
                .any(|field| field.is_empty() || field.contains(','))
        {
            return Err(Error::InvalidInput("invalid quote query"));
        }
        let mut url = self.endpoint("marketdata/v1/quotes")?;
        url.query_pairs_mut()
            .append_pair("symbols", &query.symbols.join(","))
            .append_pair(
                "indicative",
                if query.indicative { "true" } else { "false" },
            );
        if !query.fields.is_empty() {
            url.query_pairs_mut()
                .append_pair("fields", &query.fields.join(","));
        }
        self.quote_map(url).await
    }

    pub async fn quote(&self, symbol: &str) -> Result<Option<Quote>, Error> {
        if !valid_symbol(symbol) || matches!(symbol, "." | "..") {
            return Err(Error::InvalidInput("invalid quote symbol"));
        }
        let mut url = self.endpoint("marketdata/v1/")?;
        url.path_segments_mut()
            .map_err(|_| Error::InvalidInput("invalid REST base URL"))?
            .pop_if_empty()
            .push(symbol)
            .push("quotes");
        Ok(self
            .quote_map(url)
            .await?
            .remove(&symbol.to_ascii_uppercase()))
    }

    async fn quote_map(&self, url: Url) -> Result<BTreeMap<String, Quote>, Error> {
        let raw: BTreeMap<String, Value> = self.get(url, ReadKind::Market).await?;
        let mut quotes = BTreeMap::new();
        for (key, value) in raw {
            if key.eq_ignore_ascii_case("errors") {
                continue;
            }
            let mut quote: Quote =
                serde_json::from_value(value).map_err(|_| malformed("quote entry"))?;
            quote.symbol.get_or_insert_with(|| key.clone());
            if let Some(prices) = &mut quote.quote {
                prices.delta = greek(prices.delta).filter(|delta| delta.abs() <= 1.0);
                prices.gamma = greek(prices.gamma);
                prices.theta = greek(prices.theta);
                prices.vega = greek(prices.vega);
                prices.rho = greek(prices.rho);
            }
            if quotes.insert(key.to_ascii_uppercase(), quote).is_some() {
                return Err(malformed("duplicate quote symbol"));
            }
        }
        Ok(quotes)
    }

    pub async fn expirations(&self, symbol: &str) -> Result<Vec<Expiration>, Error> {
        if !valid_symbol(symbol) {
            return Err(Error::InvalidInput("invalid expiration symbol"));
        }
        let today = Utc::now().with_timezone(&New_York).date_naive();
        let key = symbol.to_ascii_uppercase();
        let mut cache = self.0.expirations.lock().await;
        if let Some((date, cached)) = cache.get(&key)
            && *date == today
        {
            return Ok(cached.clone());
        }
        let mut url = self.endpoint("marketdata/v1/expirationchain")?;
        url.query_pairs_mut().append_pair("symbol", symbol);
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            expiration_list: Vec<Value>,
        }
        let raw: Wire = self.get(url, ReadKind::Market).await?;
        let mut dates = BTreeMap::<_, Vec<Expiration>>::new();
        let had_entries = !raw.expiration_list.is_empty();
        for entry in raw.expiration_list {
            if let Ok(expiration) = serde_json::from_value::<Expiration>(entry) {
                let variants = dates.entry(expiration.expiration_date).or_default();
                if !variants.iter().any(|existing| {
                    existing.option_roots == expiration.option_roots
                        && existing.settlement_type == expiration.settlement_type
                        && existing.expiration_type == expiration.expiration_type
                        && existing.standard == expiration.standard
                }) {
                    variants.push(expiration);
                }
            }
        }
        if had_entries && dates.is_empty() {
            return Err(malformed("no valid expiration dates"));
        }
        let dates: Vec<_> = dates
            .into_values()
            .flat_map(|variants| {
                let has_metadata = variants.iter().any(has_expiration_metadata);
                variants
                    .into_iter()
                    .filter(move |variant| !has_metadata || has_expiration_metadata(variant))
            })
            .collect();
        cache.retain(|_, (date, _)| *date == today);
        if cache.len() < 128 {
            cache.insert(key, (today, dates.clone()));
        }
        Ok(dates)
    }

    pub async fn option_chain(&self, query: ChainQuery<'_>) -> Result<OptionChain, Error> {
        if !valid_symbol(query.symbol)
            || query.from_date > query.to_date
            || query.strike_count == Some(0)
            || query
                .root
                .is_some_and(|root| !valid_path_id(root) || root.len() > 6)
        {
            return Err(Error::InvalidInput("invalid option chain query"));
        }
        let mut url = self.endpoint("marketdata/v1/chains")?;
        url.query_pairs_mut()
            .append_pair("symbol", query.symbol)
            .append_pair("includeUnderlyingQuote", "true")
            .append_pair("fromDate", &query.from_date.to_string())
            .append_pair("toDate", &query.to_date.to_string());
        if let Some(side) = query.side {
            url.query_pairs_mut()
                .append_pair("contractType", side.broker());
        }
        if let Some(count) = query.strike_count {
            url.query_pairs_mut()
                .append_pair("strikeCount", &count.to_string());
        }
        let wire: WireChain = self.get(url, ReadKind::Chain).await?;
        wire.validate(&query)
    }

    pub async fn market_hours(&self, markets: &[&str], date: NaiveDate) -> Result<Markets, Error> {
        if markets.is_empty() || markets.iter().any(|market| !valid_path_id(market)) {
            return Err(Error::InvalidInput("invalid markets"));
        }
        let mut names: Vec<_> = markets
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        names.sort_unstable();
        names.dedup();
        let key = (date, names);
        let mut cache = self.0.hours.lock().await;
        cache.retain(|_, (expires, _)| *expires > Instant::now());
        if let Some((_, result)) = cache.get(&key) {
            return result.clone();
        }
        let mut url = self.endpoint("marketdata/v1/markets")?;
        for market in markets {
            url.query_pairs_mut().append_pair("markets", market);
        }
        url.query_pairs_mut().append_pair("date", &date.to_string());
        let result: Result<Markets, Error> = self.get(url, ReadKind::Market).await;
        // Missing product hours can be temporary even when the market key is present.
        let complete = result.as_ref().is_ok_and(|markets| {
            key.1.iter().all(|name| {
                markets.get(name).is_some_and(|products| {
                    name != "option"
                        || ["EQO", "IND"].iter().all(|product| {
                            products.get(*product).is_some_and(|hours| {
                                !hours.is_open
                                    || hours
                                        .session_hours
                                        .as_ref()
                                        .and_then(|sessions| sessions.regular_market.as_ref())
                                        .is_some_and(|sessions| !sessions.is_empty())
                            })
                        })
                })
            })
        });
        let ttl = Duration::from_secs(if complete { 3_600 } else { 15 });
        if cache.len() >= 128
            && let Some(key) = cache.keys().next().cloned()
        {
            cache.remove(&key);
        }
        cache.insert(key, (Instant::now() + ttl, result.clone()));
        result
    }

    pub async fn list_orders(
        &self,
        account_hash: &str,
        query: OrderQuery<'_>,
    ) -> Result<Vec<Order>, Error> {
        if query.from_entered_time > query.to_entered_time
            || query.max_results == Some(0)
            || query.status.is_some_and(|status| {
                status.is_empty() || !status.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
            })
        {
            return Err(Error::InvalidInput("invalid order list query"));
        }
        let mut url = self.account_endpoint(account_hash, "/orders")?;
        url.query_pairs_mut()
            .append_pair("fromEnteredTime", &timestamp(query.from_entered_time))
            .append_pair("toEnteredTime", &timestamp(query.to_entered_time));
        if let Some(limit) = query.max_results {
            url.query_pairs_mut()
                .append_pair("maxResults", &limit.to_string());
        }
        if let Some(status) = query.status {
            url.query_pairs_mut().append_pair("status", status);
        }
        let mut orders: Vec<Order> = self.get(url, ReadKind::Trading).await?;
        for order in &mut orders {
            redact_order(order, account_hash);
        }
        Ok(orders)
    }

    pub async fn get_order(&self, account_hash: &str, id: i64) -> Result<Order, Error> {
        if id <= 0 {
            return Err(Error::InvalidInput("invalid order ID"));
        }
        let mut order: Order = self
            .get(
                self.account_endpoint(account_hash, &format!("/orders/{id}"))?,
                ReadKind::Trading,
            )
            .await?;
        if order.order_id != id {
            return Err(malformed("unexpected order ID"));
        }
        redact_order(&mut order, account_hash);
        Ok(order)
    }

    /// Persist a send attempt before polling this future. An interrupted send
    /// must be reconciled through order history before a new submission.
    pub async fn place_order(
        &self,
        account_hash: &str,
        order: &OrderRequest,
    ) -> Result<PlaceOutcome, Error> {
        validate_order(order)?;
        let url = self.account_endpoint(account_hash, "/orders")?;
        let mut body = json!({
            "orderStrategyType": "SINGLE",
            "session": "NORMAL",
            "duration": order.duration,
            "orderType": order.order_type,
            "complexOrderStrategyType": order.complex_order_strategy_type,
            "orderLegCollection": order.order_leg_collection,
        });
        if let Some(price) = order.price {
            body["price"] = json!(price);
        }
        if let Some(price) = order.stop_price {
            body["stopPrice"] = json!(price);
        }
        let reply = self
            .mutation(Method::POST, url.clone(), account_hash, Some(&body))
            .await?;
        Ok(match reply {
            Some(Reply::Mutation { location, .. }) => location
                .as_deref()
                .and_then(|location| order_location(&url, location))
                .map_or(PlaceOutcome::Unknown, |id| PlaceOutcome::Accepted { id }),
            Some(Reply::Failure {
                status, message, ..
            }) if definitive_rejection(status) => PlaceOutcome::Rejected {
                status: status.as_u16(),
                message,
            },
            _ => PlaceOutcome::Unknown,
        })
    }

    pub async fn cancel_order(&self, account_hash: &str, id: i64) -> Result<CancelOutcome, Error> {
        if id <= 0 {
            return Err(Error::InvalidInput("invalid order ID"));
        }
        let url = self.account_endpoint(account_hash, &format!("/orders/{id}"))?;
        let reply = self
            .mutation(Method::DELETE, url, account_hash, None)
            .await?;
        match reply {
            Some(Reply::Mutation { status, .. }) if status.is_success() => {
                let mut observed = None;
                for index in 0..3 {
                    if index > 0 {
                        sleep(Duration::from_millis(250)).await;
                    }
                    if let Ok(order) = self.get_order(account_hash, id).await {
                        let terminal = order.state() == OrderState::Terminal;
                        observed = Some(Box::new(order));
                        if terminal {
                            break;
                        }
                    }
                }
                Ok(CancelOutcome::Acknowledged { order: observed })
            }
            Some(Reply::Failure {
                status, message, ..
            }) if definitive_rejection(status) => Ok(CancelOutcome::Rejected {
                status: status.as_u16(),
                message,
            }),
            _ => Ok(CancelOutcome::Unknown),
        }
    }

    pub(crate) async fn streamer_preferences(&self) -> Result<Value, Error> {
        self.get(
            self.endpoint("trader/v1/userPreference")?,
            ReadKind::Trading,
        )
        .await
    }

    pub(crate) async fn access_token(&self, rejected: Option<&str>) -> Result<Secret, Error> {
        self.0.auth.access(rejected).await
    }

    pub(crate) fn stream_slot(&self) -> Arc<Semaphore> {
        self.0.stream_running.clone()
    }

    pub(crate) fn try_lock_stream(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        self.0.auth.try_lock_stream()
    }

    pub(crate) fn allows_loopback_stream(&self) -> bool {
        self.0.loopback
    }

    fn endpoint(&self, path: &str) -> Result<Url, Error> {
        self.0
            .base
            .join(path)
            .map_err(|_| Error::InvalidInput("invalid REST URL"))
    }

    fn account_endpoint(&self, account_hash: &str, suffix: &str) -> Result<Url, Error> {
        if !valid_path_id(account_hash) {
            return Err(Error::InvalidInput("invalid account hash"));
        }
        self.endpoint(&format!("trader/v1/accounts/{account_hash}{suffix}"))
    }

    async fn get<T: DeserializeOwned>(&self, url: Url, kind: ReadKind) -> Result<T, Error> {
        let _permit = match kind {
            ReadKind::Market | ReadKind::Chain => self.0.market.try_acquire(),
            ReadKind::Trading => self.0.trading.try_acquire(),
        }
        .map_err(|_| exhausted())?;
        let _chain = if matches!(kind, ReadKind::Chain) {
            Some(
                self.0
                    .chain_requests
                    .try_acquire()
                    .map_err(|_| exhausted())?,
            )
        } else {
            None
        };
        let mut access = self.access_token(None).await?;
        let mut replayed = false;
        let mut retries = 0;
        loop {
            if matches!(kind, ReadKind::Chain) {
                self.chain_slot().await?;
            }
            let result = self
                .attempt(Method::GET, &url, access.expose(), None, None)
                .await;
            let error = match result {
                Ok(Reply::Body(body)) => {
                    return serde_json::from_slice(&body)
                        .map_err(|_| malformed("REST response shape"));
                }
                Ok(Reply::Failure {
                    status: StatusCode::UNAUTHORIZED,
                    ..
                }) if !replayed => {
                    access = self.access_token(Some(access.expose())).await?;
                    replayed = true;
                    continue;
                }
                Ok(Reply::Failure {
                    status,
                    retry_after,
                    ..
                }) => Error::Http {
                    status: status.as_u16(),
                    retry_after,
                },
                Ok(Reply::Mutation { .. }) => {
                    return Err(malformed("unexpected REST reply"));
                }
                Err(error) => error,
            };
            if matches!(kind, ReadKind::Chain)
                && let Error::Http {
                    status: 429,
                    retry_after: Some(delay),
                } = error
            {
                let mut next = self.0.next_chain.lock().await;
                let now = Instant::now();
                let until = now
                    .checked_add(delay)
                    .unwrap_or(now + Duration::from_secs(365 * 86_400));
                *next = (*next).max(until);
                if delay > OPERATION_WAIT {
                    return Err(error);
                }
            }
            if retries == 3 || !transient(&error) {
                return Err(error);
            }
            let delay = Duration::from_millis((150 << retries) + rand::random_range(0..100));
            sleep(delay).await;
            retries += 1;
        }
    }

    async fn chain_slot(&self) -> Result<(), Error> {
        let mut next = self.0.next_chain.lock().await;
        if next.saturating_duration_since(Instant::now()) > OPERATION_WAIT {
            return Err(exhausted());
        }
        sleep_until(*next).await;
        *next = Instant::now() + Duration::from_secs(1);
        Ok(())
    }

    async fn mutation(
        &self,
        method: Method,
        url: Url,
        account: &str,
        body: Option<&Value>,
    ) -> Result<Option<Reply>, Error> {
        let _permit = self
            .0
            .mutation_inflight
            .try_acquire()
            .map_err(|_| exhausted())?;
        let mut access = self.access_token(None).await?;
        self.mutation_slot(account).await?;
        let mut result = self
            .attempt(method.clone(), &url, access.expose(), body, Some(account))
            .await;
        if matches!(
            result,
            Ok(Reply::Failure {
                status: StatusCode::UNAUTHORIZED,
                ..
            })
        ) {
            access = self.access_token(Some(access.expose())).await?;
            self.mutation_slot(account).await?;
            result = self
                .attempt(method, &url, access.expose(), body, Some(account))
                .await;
        }
        Ok(result.ok())
    }

    async fn mutation_slot(&self, account: &str) -> Result<(), Error> {
        let window = Duration::from_secs(60);
        let deadline = Instant::now() + OPERATION_WAIT;
        loop {
            let mut all = self.0.mutations.lock().await;
            let now = Instant::now();
            all.retain(|_, times| {
                while times
                    .front()
                    .is_some_and(|sent| now.duration_since(*sent) >= window)
                {
                    times.pop_front();
                }
                !times.is_empty()
            });
            if all.len() >= 256 && !all.contains_key(account) {
                return Err(exhausted());
            }
            let times = all.entry(account.to_owned()).or_default();
            if times.len() < self.0.mutation_limit {
                times.push_back(now);
                return Ok(());
            }
            let next = times[0] + window;
            drop(all);
            if next > deadline {
                return Err(exhausted());
            }
            sleep_until(next).await;
        }
    }

    async fn attempt(
        &self,
        method: Method,
        url: &Url,
        token: &str,
        body: Option<&Value>,
        account: Option<&str>,
    ) -> Result<Reply, Error> {
        // The template cannot carry an account or order, unlike the address.
        let template = template(
            url.path()
                .strip_prefix(self.0.base.path())
                .unwrap_or_default(),
        );
        let verb = method.clone();
        traced(&verb, template, async {
            timeout(REQUEST_TIMEOUT, async {
                let read = method == Method::GET;
                let mut request = self.0.http.request(method, url.clone()).bearer_auth(token);
                if let Some(body) = body {
                    request = request.json(body);
                }
                let mut response = request.send().await.map_err(transport)?;
                answered(response.status());
                response_reply(&mut response, read, account.map(|account| [account, token])).await
            })
            .await
            .map_err(|_| Error::Timeout)?
        })
        .await
    }
}

/// Runs one request in its client span, which records how it failed.
pub(crate) async fn traced<T>(
    method: &Method,
    template: &'static str,
    request: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error>
where
    T: Outcome,
{
    let name = format!("{method} {template}");
    let span = tracing::info_span!(
        "http.client",
        "otel.name" = name.as_str(),
        "otel.kind" = "client",
        "otel.status_code" = Empty,
        "http.request.method" = method.as_str(),
        "url.template" = template,
        "http.response.status_code" = Empty,
        "error.type" = Empty,
        "griddle.oauth.grant_type" = Empty,
    );
    async {
        let result = request.await;
        let failure = match &result {
            Ok(reply) => reply.refused().map(|status| {
                (
                    Some(status.as_u16()),
                    std::borrow::Cow::Owned(status.as_u16().to_string()),
                )
            }),
            Err(Error::Http { status, .. }) => Some((
                Some(*status),
                std::borrow::Cow::Owned(status.to_string()),
            )),
            Err(error) => Some((None, std::borrow::Cow::Borrowed(error.kind()))),
        };
        if let Some((status, kind)) = failure {
            let span = Span::current();
            span.record("otel.status_code", "ERROR");
            span.record("error.type", kind.as_ref());
            match status {
                Some(status) => tracing::warn!(name: "broker.request.failed", { "http.request.method" = method.as_str(), "url.template" = template, "http.response.status_code" = status, "error.type" = kind.as_ref() }, "A Schwab request failed"),
                None => tracing::warn!(name: "broker.request.failed", { "http.request.method" = method.as_str(), "url.template" = template, "error.type" = kind.as_ref() }, "A Schwab request failed"),
            }
        }
        result
    }
    .instrument(span)
    .await
}

/// Records on the current client span the status Schwab answered with.
pub(crate) fn answered(status: StatusCode) {
    Span::current().record("http.response.status_code", i64::from(status.as_u16()));
}

/// A reply that may still be a refusal.
pub(crate) trait Outcome {
    fn refused(&self) -> Option<StatusCode> {
        None
    }
}

impl Outcome for Reply {
    fn refused(&self) -> Option<StatusCode> {
        match self {
            Self::Failure { status, .. } => Some(*status),
            _ => None,
        }
    }
}

/// The path of a request with its variable segments named, or `other`.
fn template(path: &str) -> &'static str {
    let segments: Vec<_> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["trader", "v1", "accounts"] => "/trader/v1/accounts",
        ["trader", "v1", "accounts", "accountNumbers"] => "/trader/v1/accounts/accountNumbers",
        ["trader", "v1", "accounts", _] => "/trader/v1/accounts/{account}",
        ["trader", "v1", "accounts", _, "orders"] => "/trader/v1/accounts/{account}/orders",
        ["trader", "v1", "accounts", _, "orders", _] => {
            "/trader/v1/accounts/{account}/orders/{order}"
        }
        ["trader", "v1", "userPreference"] => "/trader/v1/userPreference",
        ["marketdata", "v1", "quotes"] => "/marketdata/v1/quotes",
        ["marketdata", "v1", _, "quotes"] => "/marketdata/v1/{symbol}/quotes",
        ["marketdata", "v1", "expirationchain"] => "/marketdata/v1/expirationchain",
        ["marketdata", "v1", "chains"] => "/marketdata/v1/chains",
        ["marketdata", "v1", "markets"] => "/marketdata/v1/markets",
        _ => "other",
    }
}

/// An answer that cannot be used, recorded with the fixed reason why.
fn malformed(reason: &'static str) -> Error {
    tracing::warn!(name: "broker.response.malformed", { "griddle.reason" = reason }, "A Schwab answer could not be read");
    Error::Malformed(reason)
}

/// A local request budget is used up; nothing was sent.
fn exhausted() -> Error {
    tracing::warn!(
        name: "broker.budget_exhausted",
        "A local Schwab request budget was used up"
    );
    Error::RateLimited
}

async fn response_reply(
    response: &mut Response,
    read: bool,
    private: Option<[&str; 2]>,
) -> Result<Reply, Error> {
    let status = response.status();
    if !status.is_success() {
        let retry_after = retry_after(response);
        // Status remains definitive even if the body is slow, malformed, or interrupted.
        let message = if let Some(private) = private
            && definitive_rejection(status)
            && status != StatusCode::UNAUTHORIZED
        {
            let plain_text = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| {
                    value
                        .split(';')
                        .next()
                        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("text/plain"))
                });
            timeout(Duration::from_millis(250), error_body(response))
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|body| rejection_message(&body, plain_text, &private))
        } else {
            None
        };
        return Ok(Reply::Failure {
            status,
            retry_after,
            message,
        });
    }
    if read {
        return Ok(Reply::Body(bounded_body(response, BODY_LIMIT).await?));
    }
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    Ok(Reply::Mutation { status, location })
}

fn rejection_message(body: &[u8], plain_text: bool, private: &[&str]) -> Option<String> {
    fn description(value: &Value) -> Option<&str> {
        [
            "statusDescription",
            "message",
            "error_description",
            "detail",
        ]
        .iter()
        .filter_map(|key| value.get(key)?.as_str())
        .find(|text| !text.trim().is_empty())
    }
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return if plain_text {
            safe_message(std::str::from_utf8(body).ok()?, private)
        } else {
            None
        };
    };
    let message = description(&value)
        .or_else(|| {
            value
                .get("errors")?
                .as_array()?
                .iter()
                .find_map(|error| description(error).or_else(|| error.as_str()))
        })
        .or_else(|| description(value.get("error")?))
        .or_else(|| value.as_str())?;
    safe_message(message, private)
}

fn redact_order(order: &mut Order, account: &str) {
    order.status_description = order
        .status_description
        .as_deref()
        .and_then(|text| safe_message(text, &[account]));
    for child in order.child_order_strategies.iter_mut().flatten() {
        redact_order(child, account);
    }
}

fn safe_message(message: &str, private: &[&str]) -> Option<String> {
    const MAX_CHARS: usize = 240;
    let mut message: String = message
        .chars()
        .take(4_096)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    for secret in private.iter().filter(|secret| !secret.is_empty()) {
        message = message.replace(secret, "[redacted]");
    }
    let mut redacting = false;
    let mut words = Vec::new();
    for word in message.split_whitespace() {
        let (label, value) = word.split_once(['=', ':']).unwrap_or((word, ""));
        let label: String = label
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .flat_map(char::to_lowercase)
            .collect();
        let sensitive = matches!(
            label.as_str(),
            "authorization"
                | "bearer"
                | "basic"
                | "password"
                | "token"
                | "accesstoken"
                | "refreshtoken"
                | "idtoken"
                | "clientsecret"
                | "appsecret"
                | "appkey"
                | "apikey"
                | "accountnumber"
                | "accounthash"
                | "hashvalue"
                | "clientid"
        );
        let identifier = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric());
        let account_number =
            identifier.len() >= 7 && identifier.bytes().all(|ch| ch.is_ascii_digit());
        let opaque = identifier.len() >= 20
            && identifier.bytes().any(|ch| ch.is_ascii_digit())
            && identifier.bytes().any(|ch| ch.is_ascii_alphabetic());
        let redact = redacting
            || sensitive
            || account_number
            || opaque
            || word.contains('@')
            || word.contains("://");
        words.push(if redact { "[redacted]" } else { word });
        let scheme = value.trim_matches(|ch: char| !ch.is_ascii_alphabetic());
        redacting = (redacting && label.is_empty())
            || (sensitive
                && (value.is_empty()
                    || scheme.eq_ignore_ascii_case("bearer")
                    || scheme.eq_ignore_ascii_case("basic")));
    }
    let message: String = words.join(" ").chars().take(MAX_CHARS).collect();
    (!message.is_empty()).then_some(message)
}

fn checked_base(mut url: Url) -> Result<Url, Error> {
    let production = url.scheme() == "https"
        && url.host_str() == Some("api.schwabapi.com")
        && url.port_or_known_default() == Some(443);
    let test_endpoint = is_loopback(&url) && matches!(url.scheme(), "http" | "https");
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
        || !(production || test_endpoint)
    {
        return Err(Error::InvalidInput("invalid Schwab base URL"));
    }
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .map_err(|_| Error::InvalidInput("invalid Schwab base URL"))?
            .push("");
    }
    Ok(url)
}

pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    }
}

fn timestamp(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn position_fields(mut url: Url, positions: bool) -> Url {
    if positions {
        url.query_pairs_mut().append_pair("fields", "positions");
    }
    url
}

fn valid_path_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn valid_symbol(symbol: &str) -> bool {
    !symbol.trim().is_empty() && symbol.len() <= 128 && !symbol.chars().any(char::is_control)
}

fn order_location(request: &Url, location: &str) -> Option<i64> {
    // Validate the written path before URL normalization can remove dot segments.
    let expected_prefix = format!("{}/", request.path());
    if location.contains(['\\', '%']) || location.split('/').any(|part| matches!(part, "." | ".."))
    {
        return None;
    }
    let location = request.join(location).ok()?;
    if location.origin() != request.origin()
        || location.query().is_some()
        || location.fragment().is_some()
        || !location.username().is_empty()
        || location.password().is_some()
    {
        return None;
    }
    let id = location.path().strip_prefix(&expected_prefix)?;
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    id.parse().ok().filter(|id| *id > 0)
}

fn definitive_rejection(status: StatusCode) -> bool {
    status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT
}

fn has_expiration_metadata(item: &Expiration) -> bool {
    !item.option_roots.is_empty()
        || item.settlement_type.is_some()
        || item.expiration_type.is_some()
        || item.standard.is_some()
}

fn transient(error: &Error) -> bool {
    matches!(
        error,
        Error::Transport
            | Error::Timeout
            | Error::Http {
                status: 408 | 429 | 500..=599,
                ..
            }
    )
}

fn validate_order(order: &OrderRequest) -> Result<(), Error> {
    let count = order.order_leg_collection.len();
    let price_valid = match (order.order_type, order.price, order.stop_price) {
        (OrderType::Market, None, None) => order.duration == OrderDuration::Day,
        (OrderType::Stop, None, Some(price)) => count == 1 && price.is_finite() && price > 0.0,
        (OrderType::Market | OrderType::Stop, _, _) => false,
        (OrderType::NetZero, Some(price), None) => price == 0.0,
        (_, Some(price), None) => price.is_finite() && price > 0.0,
        _ => false,
    };
    if !(1..=4).contains(&count)
        || (count == 1
            && (!matches!(
                order.order_type,
                OrderType::Limit | OrderType::Market | OrderType::Stop
            ) || order.complex_order_strategy_type != ComplexStrategy::None))
        || (count > 1
            && (order.order_type == OrderType::Limit
                || order.complex_order_strategy_type == ComplexStrategy::None))
        || !price_valid
    {
        return Err(Error::InvalidInput("invalid order package"));
    }
    for leg in &order.order_leg_collection {
        let option = leg.instrument.asset_type == AssetType::Option;
        let symbol = &leg.instrument.symbol;
        if leg.quantity == 0
            || !valid_symbol(symbol)
            || option == matches!(leg.instruction, Instruction::Buy | Instruction::Sell)
            || (option && (symbol.len() != 21 || option_wire_parts(symbol).is_none()))
            || (order.order_type == OrderType::Stop
                && !matches!(
                    leg.instruction,
                    Instruction::BuyToClose | Instruction::SellToClose
                ))
        {
            return Err(Error::InvalidInput("invalid order leg"));
        }
    }
    let buy_count = order
        .order_leg_collection
        .iter()
        .filter(|leg| leg.instruction.buys())
        .count();
    if (order.order_type == OrderType::NetDebit && buy_count == 0)
        || (order.order_type == OrderType::NetCredit && buy_count == count)
    {
        return Err(Error::InvalidInput(
            "order side conflicts with its net price direction",
        ));
    }
    Ok(())
}

type ExpirationMap = BTreeMap<String, BTreeMap<String, Vec<WireContract>>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireChain {
    symbol: String,
    status: Option<String>,
    underlying_price: Option<f64>,
    underlying: Option<WireUnderlying>,
    call_exp_date_map: Option<ExpirationMap>,
    put_exp_date_map: Option<ExpirationMap>,
}

#[derive(Deserialize)]
struct WireUnderlying {
    bid: Option<f64>,
    ask: Option<f64>,
    last: Option<f64>,
    mark: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireContract {
    symbol: String,
    option_root: Option<String>,
    put_call: OptionSide,
    strike_price: f64,
    expiration_date: String,
    settlement_type: Option<String>,
    exercise_type: Option<String>,
    multiplier: Option<f64>,
    bid: Option<f64>,
    ask: Option<f64>,
    last: Option<f64>,
    mark: Option<f64>,
    volatility: Option<f64>,
    delta: Option<f64>,
    gamma: Option<f64>,
    theta: Option<f64>,
    vega: Option<f64>,
    rho: Option<f64>,
    open_interest: Option<i64>,
    total_volume: Option<i64>,
}

impl WireChain {
    fn validate(self, query: &ChainQuery<'_>) -> Result<OptionChain, Error> {
        if !self.symbol.eq_ignore_ascii_case(query.symbol)
            || self
                .status
                .as_ref()
                .is_some_and(|status| !status.eq_ignore_ascii_case("SUCCESS"))
        {
            return Err(malformed("unexpected option chain"));
        }
        let mut contracts = Vec::new();
        for (side, map) in [
            (OptionSide::Call, self.call_exp_date_map),
            (OptionSide::Put, self.put_exp_date_map),
        ] {
            if query.side.is_some_and(|requested| requested != side) {
                continue;
            }
            let map = map
                .filter(|map| !map.is_empty())
                .ok_or_else(|| malformed("missing requested chain side"))?;
            let mut seen = BTreeSet::new();
            for (key, strikes) in map {
                let (date, dte) = key
                    .split_once(':')
                    .ok_or_else(|| malformed("invalid chain expiration key"))?;
                let date = written_date(date)
                    .filter(|date| (*date >= query.from_date) && (*date <= query.to_date))
                    .ok_or_else(|| malformed("unexpected chain expiration"))?;
                if !seen.insert(date) || dte.parse::<u32>().is_err() {
                    return Err(malformed("invalid chain expiration key"));
                }
                for (strike, entries) in strikes {
                    let strike: f64 = strike
                        .parse()
                        .ok()
                        .filter(|strike: &f64| strike.is_finite() && *strike >= 0.0)
                        .ok_or_else(|| malformed("invalid chain strike key"))?;
                    for contract in entries {
                        contracts.push(contract.validate(date, strike, side)?);
                    }
                }
            }
        }
        if let Some(root) = query.root {
            contracts.retain(|contract| contract.root.eq_ignore_ascii_case(root));
        }
        let underlying_price = positive(self.underlying_price).or_else(|| {
            let underlying = self.underlying?;
            positive(underlying.last)
                .or_else(|| positive(underlying.mark))
                .or_else(|| {
                    let (bid, ask) = (underlying.bid?, underlying.ask?);
                    (bid >= 0.0 && ask >= bid && ask > 0.0).then(|| bid.midpoint(ask))
                })
        });
        Ok(OptionChain {
            symbol: self.symbol,
            underlying_price,
            contracts,
        })
    }
}

impl WireContract {
    fn validate(
        self,
        date: NaiveDate,
        strike: f64,
        side: OptionSide,
    ) -> Result<OptionContract, Error> {
        let (root, suffix) = option_wire_parts(&self.symbol)
            .ok_or_else(|| malformed("invalid chain option symbol"))?;
        let wire_strike = suffix[7..]
            .parse::<u32>()
            .ok()
            .map(|strike| strike as f64 / 1_000.0);
        if self.put_call != side
            || self.strike_price != strike
            || written_date(&self.expiration_date) != Some(date)
            || self
                .option_root
                .as_ref()
                .is_some_and(|value| !value.eq_ignore_ascii_case(root))
            || suffix[..6] != date.format("%y%m%d").to_string()
            || suffix.as_bytes()[6] != side.broker().as_bytes()[0]
            || wire_strike != Some(strike)
        {
            return Err(malformed("chain contract disagrees with its keys"));
        }
        let root = root.to_ascii_uppercase();
        Ok(OptionContract {
            symbol: self.symbol,
            root,
            side,
            strike,
            expiration_date: date,
            settlement_type: self.settlement_type,
            exercise_type: self.exercise_type,
            multiplier: self.multiplier,
            bid: self.bid,
            ask: self.ask,
            last: self.last,
            mark: self.mark,
            volatility: self.volatility.filter(|iv| *iv > 0.0).map(|iv| iv / 100.0),
            delta: greek(self.delta).filter(|delta| delta.abs() <= 1.0),
            gamma: greek(self.gamma),
            theta: greek(self.theta),
            vega: greek(self.vega),
            rho: greek(self.rho),
            open_interest: self.open_interest,
            total_volume: self.total_volume,
        })
    }
}

fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value > 0.0)
}

fn greek(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value != -999.0)
}

fn written_date(value: &str) -> Option<NaiveDate> {
    let date = value.get(..10)?;
    if value.len() > 10 {
        DateTime::parse_from_rfc3339(value)
            .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f%z"))
            .ok()?;
    }
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::template;

    #[test]
    fn a_path_is_recorded_with_its_variable_parts_named() {
        let hash = "0F".repeat(32);
        for (path, expected) in [
            ("trader/v1/accounts", "/trader/v1/accounts"),
            (
                "trader/v1/accounts/accountNumbers",
                "/trader/v1/accounts/accountNumbers",
            ),
            (
                "/trader/v1/accounts/{hash}",
                "/trader/v1/accounts/{account}",
            ),
            (
                "/trader/v1/accounts/{hash}/orders",
                "/trader/v1/accounts/{account}/orders",
            ),
            (
                "/trader/v1/accounts/{hash}/orders/1002003004",
                "/trader/v1/accounts/{account}/orders/{order}",
            ),
            ("/trader/v1/userPreference", "/trader/v1/userPreference"),
            ("/marketdata/v1/quotes", "/marketdata/v1/quotes"),
            (
                "/marketdata/v1/%24SPX/quotes",
                "/marketdata/v1/{symbol}/quotes",
            ),
            (
                "/marketdata/v1/expirationchain",
                "/marketdata/v1/expirationchain",
            ),
            ("/marketdata/v1/chains", "/marketdata/v1/chains"),
            ("/marketdata/v1/markets", "/marketdata/v1/markets"),
            ("/trader/v1/accounts/{hash}/transactions", "other"),
            ("/trader/v2/accounts", "other"),
            ("/{hash}", "other"),
        ] {
            assert_eq!(template(&path.replace("{hash}", &hash)), expected, "{path}");
        }
    }
}
