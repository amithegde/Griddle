use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, RwLock},
    time::Duration,
};

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    sync::{broadcast, watch},
    time::{Instant, interval, sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use tracing::{Instrument, Span, field::Empty};
use url::Url;

use crate::{Error, SchwabClient, Secret, rest::is_loopback, types::option_wire_parts};

const MAX_KEYS: usize = 1_000;
const COMMAND_KEYS: usize = 100;
const MESSAGE_LIMIT: usize = 10_000_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DATA_TIMEOUT: Duration = Duration::from_secs(10);
const EQUITY_FIELDS: &str = "0,1,2,3,4,5,8,10,11,12,32,33,34,35";
const OPTION_FIELDS: &str =
    "0,2,3,4,5,6,7,8,9,10,13,16,17,20,27,28,29,30,31,32,33,34,35,37,38,39,43,49,52,53,55";
const ACTIVITY_FIELDS: &str = "0,1,2,3";

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Desired = BTreeMap<Key, Subscription>;
type Cache = Arc<RwLock<BTreeMap<Key, StreamQuote>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum StreamService {
    Equities,
    Options,
    AccountActivity,
}

impl StreamService {
    const ALL: [Self; 3] = [Self::Equities, Self::Options, Self::AccountActivity];

    fn wire(self) -> &'static str {
        match self {
            Self::Equities => "LEVELONE_EQUITIES",
            Self::Options => "LEVELONE_OPTIONS",
            Self::AccountActivity => "ACCT_ACTIVITY",
        }
    }

    fn fields(self) -> &'static str {
        match self {
            Self::Equities => EQUITY_FIELDS,
            Self::Options => OPTION_FIELDS,
            Self::AccountActivity => ACTIVITY_FIELDS,
        }
    }

    fn bbo(self) -> (u8, u8, u8, u8) {
        match self {
            Self::Equities => (1, 2, 34, 35),
            Self::Options => (2, 3, 38, 39),
            Self::AccountActivity => (0, 0, 0, 0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    service: StreamService,
    normalized: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    service: StreamService,
    symbol: String,
    required: bool,
}

impl Subscription {
    pub fn equity(symbol: &str) -> Result<Self, Error> {
        let symbol = symbol.trim();
        if symbol.is_empty()
            || symbol.len() > 128
            || symbol.starts_with('$')
            || symbol.contains(',')
            || symbol
                .chars()
                .any(|char| char.is_control() || char.is_whitespace())
        {
            return Err(Error::InvalidInput("invalid stream equity symbol"));
        }
        Ok(Self {
            service: StreamService::Equities,
            symbol: symbol.to_ascii_uppercase(),
            required: true,
        })
    }

    pub fn option(padded_osi_symbol: &str) -> Result<Self, Error> {
        if padded_osi_symbol.len() != 21 || option_wire_parts(padded_osi_symbol).is_none() {
            return Err(Error::InvalidInput(
                "stream options require a padded OSI symbol",
            ));
        }
        Ok(Self {
            service: StreamService::Options,
            symbol: padded_osi_symbol.to_owned(),
            required: true,
        })
    }

    pub fn account_activity() -> Self {
        Self {
            service: StreamService::AccountActivity,
            symbol: "Account Activity".to_owned(),
            required: true,
        }
    }

    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    pub fn service(&self) -> StreamService {
        self.service
    }

    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    fn key(&self) -> Key {
        Key {
            service: self.service,
            normalized: normalized_stream_key(&self.symbol),
        }
    }
}

pub fn normalized_stream_key(symbol: &str) -> String {
    symbol
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MarketActivity {
    pub equities_open: bool,
    pub equity_options_open: bool,
    pub index_options_open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Feed {
    Equity,
    EquityOption,
    IndexOption,
}

impl Feed {
    const ALL: [Self; 3] = [Self::Equity, Self::EquityOption, Self::IndexOption];

    fn is_open(self, market: MarketActivity) -> bool {
        match self {
            Self::Equity => market.equities_open,
            Self::EquityOption => market.equity_options_open,
            Self::IndexOption => market.index_options_open,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamQuote {
    pub service: StreamService,
    pub symbol: String,
    pub delayed: Option<bool>,
    pub fields: BTreeMap<u8, Value>,
    #[serde(skip)]
    updated: Option<Instant>,
    #[serde(skip)]
    feed: Feed,
}

impl StreamQuote {
    pub fn bid(&self) -> Option<f64> {
        self.fields
            .get(&self.service.bbo().0)
            .and_then(Value::as_f64)
    }

    pub fn ask(&self) -> Option<f64> {
        self.fields
            .get(&self.service.bbo().1)
            .and_then(Value::as_f64)
    }

    pub fn timestamp_ms(&self) -> Option<i64> {
        let (_, _, quote, trade) = self.service.bbo();
        number(self.fields.get(&quote)).or_else(|| number(self.fields.get(&trade)))
    }

    /// Whether the stream refreshed this quote lately. A silent feed also
    /// marks its quotes old.
    pub fn is_recent(&self) -> bool {
        self.updated
            .is_some_and(|updated| updated.elapsed() <= Duration::from_secs(30))
    }

    fn usable(&self) -> bool {
        if self.delayed != Some(false) || !self.is_recent() {
            return false;
        }
        if let Some(timestamp) = self.timestamp_ms()
            && !(-2_000..=30_000).contains(&Utc::now().timestamp_millis().saturating_sub(timestamp))
        {
            return false;
        }
        matches!((self.bid(), self.ask()), (Some(bid), Some(ask)) if bid >= 0.0 && ask > 0.0 && bid <= ask)
    }
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Connected,
    Disconnected,
    Heartbeat {
        timestamp_ms: i64,
    },
    QuoteUpdated {
        service: StreamService,
        symbol: String,
    },
    AccountActivity {
        sequence: Option<i64>,
    },
    FeedStale {
        feed: Feed,
    },
    CommandRejected {
        service: Option<StreamService>,
        code: i64,
    },
    Error {
        kind: &'static str,
    },
}

#[derive(Default)]
struct Control {
    desired: Desired,
    market: MarketActivity,
    closed: bool,
}

#[derive(Clone)]
pub struct StreamHandle {
    control: watch::Sender<Control>,
    events: broadcast::Sender<StreamEvent>,
    stopped: watch::Receiver<bool>,
    cache: Cache,
}

impl StreamHandle {
    pub fn subscribe(
        &self,
        subscriptions: impl IntoIterator<Item = Subscription>,
    ) -> Result<(), Error> {
        let mut additions = Desired::new();
        for subscription in subscriptions {
            additions.insert(subscription.key(), subscription);
            if additions.len() > MAX_KEYS {
                return Err(Error::StreamCapacity);
            }
        }
        let mut result = Ok(());
        self.control.send_if_modified(|control| {
            if control.closed || self.control.is_closed() {
                result = Err(Error::StreamClosed);
                return false;
            }
            let new_count = additions
                .keys()
                .filter(|key| !control.desired.contains_key(*key))
                .count();
            if control.desired.len() + new_count > MAX_KEYS {
                result = Err(Error::StreamCapacity);
                return false;
            }
            control.desired.append(&mut additions);
            true
        });
        result
    }

    pub fn unsubscribe<'a>(
        &self,
        subscriptions: impl IntoIterator<Item = &'a Subscription>,
    ) -> Result<(), Error> {
        let keys: BTreeSet<_> = subscriptions.into_iter().map(Subscription::key).collect();
        let mut result = Ok(());
        self.control.send_if_modified(|control| {
            if control.closed || self.control.is_closed() {
                result = Err(Error::StreamClosed);
                return false;
            }
            let mut removed = false;
            let mut cache = self.cache.write().expect("stream cache lock");
            for key in keys {
                cache.remove(&key);
                removed |= control.desired.remove(&key).is_some();
            }
            removed
        });
        result
    }

    pub fn events(&self) -> broadcast::Receiver<StreamEvent> {
        self.events.subscribe()
    }

    pub fn set_market_activity(&self, market: MarketActivity) {
        self.control.send_if_modified(|control| {
            let changed = control.market != market;
            control.market = market;
            changed
        });
    }

    /// What the last `set_market_activity` said.
    pub fn market_activity(&self) -> MarketActivity {
        self.control.borrow().market
    }

    /// Returns a realtime, fresh, usable BBO. A miss should fall back to REST.
    pub fn quote(&self, service: StreamService, symbol: &str) -> Option<StreamQuote> {
        self.snapshot(service, symbol).filter(StreamQuote::usable)
    }

    /// Latest merged fields for diagnostics, including delayed or incomplete data.
    pub fn snapshot(&self, service: StreamService, symbol: &str) -> Option<StreamQuote> {
        let key = Key {
            service,
            normalized: normalized_stream_key(symbol),
        };
        let control = self.control.borrow();
        if control.closed || !control.desired.contains_key(&key) {
            return None;
        }
        self.cache
            .read()
            .expect("stream cache lock")
            .get(&key)
            .cloned()
    }

    pub async fn shutdown(&self) {
        self.control.send_modify(|control| control.closed = true);
        let _ = self.stopped.clone().wait_for(|stopped| *stopped).await;
    }
}

impl SchwabClient {
    /// Starts one owner for this client and its clones. The owner opens the
    /// socket when the first subscription is requested.
    pub fn start_stream(&self) -> Result<StreamHandle, Error> {
        let slot = self
            .stream_slot()
            .try_acquire_owned()
            .map_err(|_| Error::StreamCapacity)?;
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| Error::InvalidInput("stream requires a Tokio runtime"))?;
        let (control, desired) = watch::channel(Control::default());
        let (stopped_tx, stopped) = watch::channel(false);
        let (events, _) = broadcast::channel(512);
        let cache = Cache::default();
        let handle = StreamHandle {
            control,
            events: events.clone(),
            stopped,
            cache: cache.clone(),
        };
        let client = self.clone();
        runtime.spawn(async move {
            run_owner(
                client,
                desired,
                Shared { events, cache },
                PrefCache::default(),
            )
            .await;
            drop(slot);
            let _ = stopped_tx.send(true);
        });
        Ok(handle)
    }
}

#[derive(Clone)]
struct Shared {
    events: broadcast::Sender<StreamEvent>,
    cache: Cache,
}

impl Shared {
    fn emit(&self, event: StreamEvent) {
        record(&event);
        let _ = self.events.send(event);
    }

    fn clear(&self) {
        self.cache.write().expect("stream cache lock").clear();
    }
}

/// Records the stream's state changes and faults. Quotes, heartbeats and
/// account activity are too many to keep and carry what is not recorded.
fn record(event: &StreamEvent) {
    match event {
        StreamEvent::Connected => {
            tracing::info!(name: "stream.connected", "The stream connected");
        }
        StreamEvent::Disconnected => {
            tracing::info!(name: "stream.disconnected", "The stream disconnected");
        }
        StreamEvent::Error { kind } => {
            tracing::warn!(name: "stream.fault", { "griddle.reason" = *kind }, "The stream failed")
        }
        StreamEvent::CommandRejected { service, code } => {
            tracing::warn!(name: "stream.command_rejected", { "griddle.stream.service" = match service {
                Some(StreamService::Equities) => "equities",
                Some(StreamService::Options) => "options",
                Some(StreamService::AccountActivity) => "accountActivity",
                None => "admin",
            }, "griddle.stream.code" = *code }, "Schwab rejected a stream command")
        }
        StreamEvent::FeedStale { feed } => {
            tracing::warn!(name: "stream.feed_stale", { "griddle.stream.feed" = match feed {
                Feed::Equity => "equity",
                Feed::EquityOption => "equityOption",
                Feed::IndexOption => "indexOption",
            } }, "A quote feed is stale")
        }
        StreamEvent::Heartbeat { .. }
        | StreamEvent::QuoteUpdated { .. }
        | StreamEvent::AccountActivity { .. } => {}
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preferences {
    streamer_socket_url: String,
    schwab_client_customer_id: String,
    schwab_client_correl_id: String,
    schwab_client_channel: String,
    schwab_client_function_id: String,
}

#[derive(Default)]
struct PrefCache {
    cached: Option<(Instant, Preferences)>,
    retry_at: Option<Instant>,
}

impl PrefCache {
    async fn fetch(&mut self, client: &SchwabClient) -> Result<Preferences, Fault> {
        if let Some((time, preferences)) = &self.cached
            && time.elapsed() < Duration::from_secs(3600)
        {
            return Ok(preferences.clone());
        }
        if let Some(retry) = self.retry_at
            && retry > Instant::now()
        {
            return Err(Fault::Preferences);
        }
        let result = fetch_preferences(client).await;
        match &result {
            Ok(preferences) => {
                self.cached = Some((Instant::now(), preferences.clone()));
                self.retry_at = None;
            }
            Err(_) => self.retry_at = Some(Instant::now() + Duration::from_secs(300)),
        }
        result
    }
}

async fn fetch_preferences(client: &SchwabClient) -> Result<Preferences, Fault> {
    let value = client
        .streamer_preferences()
        .await
        .map_err(|error| match error {
            Error::AuthorizationRequired => Fault::Authorization,
            _ => Fault::Preferences,
        })?;
    let first = value
        .get("streamerInfo")
        .and_then(|infos| infos.get(0))
        .ok_or(Fault::Preferences)?;
    let preferences: Preferences =
        serde_json::from_value(first.clone()).map_err(|_| Fault::Preferences)?;
    let url = Url::parse(&preferences.streamer_socket_url).map_err(|_| Fault::Preferences)?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "wss"
            || (url.scheme() == "ws" && client.allows_loopback_stream() && is_loopback(&url)))
        || [
            &preferences.schwab_client_customer_id,
            &preferences.schwab_client_correl_id,
            &preferences.schwab_client_channel,
            &preferences.schwab_client_function_id,
        ]
        .iter()
        .any(|value| value.trim().is_empty())
    {
        return Err(Fault::Preferences);
    }
    Ok(preferences)
}

#[derive(Debug)]
enum Fault {
    Socket,
    Timeout,
    Preferences,
    Authorization,
    Code(i64),
}

impl Fault {
    fn label(&self) -> &'static str {
        match self {
            Self::Socket => "connection lost",
            Self::Timeout => "stream deadline expired",
            Self::Preferences => "streamer preferences unavailable",
            Self::Authorization => "stream authorization required",
            Self::Code(_) => "stream command rejected",
        }
    }
}

async fn run_owner(
    client: SchwabClient,
    mut control: watch::Receiver<Control>,
    shared: Shared,
    mut preferences: PrefCache,
) {
    let mut failures = 0u32;
    let mut rejected_token = None;
    let mut lease = None;
    loop {
        if control.borrow().desired.is_empty() {
            lease = None;
        }
        if control
            .wait_for(|state| state.closed || !state.desired.is_empty())
            .await
            .is_err()
            || control.borrow().closed
        {
            break;
        }
        let mut interrupt = control.clone();
        if lease.is_none() {
            lease = match client.try_lock_stream() {
                Ok(Some(guard)) => Some(guard),
                result => {
                    let kind = if result.is_err() {
                        "streamer ownership store unavailable"
                    } else {
                        "streamer already owned by another process"
                    };
                    shared.emit(StreamEvent::Error { kind });
                    tokio::select! {
                        _ = idle_or_closed(&mut interrupt) => {}
                        _ = sleep(Duration::from_secs(15)) => {}
                    }
                    continue;
                }
            };
        }
        let opened = tokio::select! {
            _ = idle_or_closed(&mut interrupt) => continue,
            opened = connecting(&client, &mut preferences, rejected_token.take()) => opened,
        };
        let mut delivery = None;
        let mut was_connected = false;
        let result = match opened {
            Ok((mut session, token)) => {
                let result = tokio::select! {
                    _ = interrupt.wait_for(|state| state.closed) => None,
                    result = session.run(token.expose(), &mut control, &shared) => Some(result),
                };
                was_connected = session.logged_in;
                delivery = session.delivering_since.filter(|_| {
                    session
                        .last_delivery
                        .is_some_and(|time| time.elapsed() < Duration::from_secs(60))
                });
                if matches!(result, Some(Err(Fault::Code(3)))) {
                    rejected_token = Some(token);
                }
                shared.clear();
                session.close().await;
                result
            }
            Err(error) => Some(Err(error)),
        };
        if was_connected {
            shared.emit(StreamEvent::Disconnected);
        }
        let Some(Err(fault)) = result else {
            failures = 0;
            continue;
        };
        if matches!(fault, Fault::Code(20)) {
            preferences = PrefCache::default();
        }
        shared.emit(StreamEvent::Error {
            kind: fault.label(),
        });
        if delivery.is_some_and(|time| time.elapsed() >= Duration::from_secs(60)) {
            failures = 0;
        }
        failures = failures.saturating_add(1);
        let delay = backoff(failures, &fault, preferences.retry_at);
        tokio::select! {
            _ = idle_or_closed(&mut interrupt) => {}
            _ = sleep(delay) => {}
        }
    }
    shared.clear();
}

async fn idle_or_closed(control: &mut watch::Receiver<Control>) {
    let _ = control
        .wait_for(|state| state.closed || state.desired.is_empty())
        .await;
}

fn backoff(failures: u32, fault: &Fault, preference_retry: Option<Instant>) -> Duration {
    if failures >= 8 {
        return Duration::from_secs(900);
    }
    if matches!(fault, Fault::Code(12 | 30) | Fault::Authorization) {
        return Duration::from_secs(300);
    }
    if matches!(fault, Fault::Preferences)
        && let Some(retry) = preference_retry
    {
        return retry.saturating_duration_since(Instant::now());
    }
    let seconds = (2u64 << failures.saturating_sub(1).min(6)).min(120);
    let jitter = rand::random_range(0.75..=1.25);
    Duration::from_secs_f64((seconds as f64 * jitter).clamp(2.0, 120.0))
}

/// `open`, in its span.
async fn connecting(
    client: &SchwabClient,
    cache: &mut PrefCache,
    rejected: Option<Secret>,
) -> Result<(Session, Secret), Fault> {
    let span = tracing::info_span!(
        "stream.connect",
        "otel.status_code" = Empty,
        "error.type" = Empty,
    );
    async {
        let opened = open(client, cache, rejected).await;
        if let Err(fault) = &opened {
            let span = Span::current();
            span.record("otel.status_code", "ERROR");
            span.record("error.type", fault.label());
        }
        opened
    }
    .instrument(span)
    .await
}

async fn open(
    client: &SchwabClient,
    cache: &mut PrefCache,
    rejected: Option<Secret>,
) -> Result<(Session, Secret), Fault> {
    if rejected.is_some() {
        client
            .access_token(rejected.as_ref().map(Secret::expose))
            .await
            .map_err(auth_fault)?;
    }
    let preferences = cache.fetch(client).await?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MESSAGE_LIMIT))
        .max_frame_size(Some(MESSAGE_LIMIT));
    let (socket, _) = timeout(
        CONNECT_TIMEOUT,
        connect_async_with_config(&preferences.streamer_socket_url, Some(config), false),
    )
    .await
    .map_err(|_| Fault::Timeout)?
    .map_err(|_| Fault::Socket)?;
    let token = client.access_token(None).await.map_err(auth_fault)?;
    Ok((Session::new(socket, preferences), token))
}

fn auth_fault(error: Error) -> Fault {
    match error {
        Error::AuthorizationRequired => Fault::Authorization,
        _ => Fault::Socket,
    }
}

struct Session {
    socket: Socket,
    preferences: Preferences,
    request_id: u64,
    logged_in: bool,
    active: BTreeMap<Key, Subscription>,
    blocked: BTreeSet<Key>,
    capacity_blocked: BTreeSet<Key>,
    attempts: BTreeMap<Key, u8>,
    saturated: bool,
    batch_limit: usize,
    service_retry: BTreeMap<StreamService, Instant>,
    activity_seen: BTreeSet<i64>,
    activity_order: VecDeque<i64>,
    freshness: BTreeMap<Feed, (Instant, bool)>,
    last_frame: Instant,
    last_ping: Instant,
    pending_pong: Option<Instant>,
    delivering_since: Option<Instant>,
    last_delivery: Option<Instant>,
}

struct Command {
    service: Option<StreamService>,
    name: &'static str,
    entries: Vec<Subscription>,
}

impl Command {
    fn parameters(&self) -> Value {
        let keys = self
            .entries
            .iter()
            .map(Subscription::symbol)
            .collect::<Vec<_>>()
            .join(",");
        if self.name == "UNSUBS" {
            json!({ "keys": keys })
        } else if let Some(service) = self.service {
            json!({ "keys": keys, "fields": service.fields() })
        } else {
            json!({})
        }
    }
}

impl Session {
    fn new(socket: Socket, preferences: Preferences) -> Self {
        let now = Instant::now();
        Self {
            socket,
            preferences,
            request_id: 0,
            logged_in: false,
            active: BTreeMap::new(),
            blocked: BTreeSet::new(),
            attempts: BTreeMap::new(),
            capacity_blocked: BTreeSet::new(),
            saturated: false,
            batch_limit: COMMAND_KEYS,
            service_retry: BTreeMap::new(),
            activity_seen: BTreeSet::new(),
            activity_order: VecDeque::new(),
            freshness: BTreeMap::new(),
            last_frame: now,
            last_ping: now,
            pending_pong: None,
            delivering_since: None,
            last_delivery: None,
        }
    }

    async fn run(
        &mut self,
        token: &str,
        control: &mut watch::Receiver<Control>,
        shared: &Shared,
    ) -> Result<(), Fault> {
        let params = json!({
            "Authorization": token,
            "SchwabClientChannel": self.preferences.schwab_client_channel,
            "SchwabClientFunctionId": self.preferences.schwab_client_function_id,
        });
        let code = self
            .command(None, "LOGIN", params, CONNECT_TIMEOUT, control, shared)
            .await?;
        if !success(code) {
            shared.emit(StreamEvent::CommandRejected {
                service: None,
                code,
            });
            return Err(Fault::Code(code));
        }
        self.logged_in = true;
        shared.emit(StreamEvent::Connected);
        let mut tick = interval(Duration::from_millis(250));
        loop {
            if control.borrow().closed {
                return Ok(());
            }
            let maybe_command = self.next_command(&control.borrow_and_update().desired);
            if let Some(command) = maybe_command {
                let result = self
                    .command(
                        command.service,
                        command.name,
                        command.parameters(),
                        DATA_TIMEOUT,
                        control,
                        shared,
                    )
                    .await?;
                self.command_result(command, result, shared)?;
                self.maintain(control, shared).await?;
                continue;
            }
            if control.borrow().desired.is_empty() {
                return Ok(());
            }
            tokio::select! {
                _ = tick.tick() => self.maintain(control, shared).await?,
                changed = control.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                }
                frame = self.socket.next() => {
                    self.frame(frame, None, control, shared).await?;
                }
            }
        }
    }

    fn next_command(&mut self, desired: &Desired) -> Option<Command> {
        self.blocked.retain(|key| desired.contains_key(key));
        self.attempts.retain(|key, _| desired.contains_key(key));
        let prior_capacity = self.capacity_blocked.len();
        self.capacity_blocked
            .retain(|key| desired.contains_key(key));
        if prior_capacity != self.capacity_blocked.len() {
            self.saturated = false;
        }
        let needed_required = desired.iter().any(|(key, sub)| {
            sub.required && !self.active.contains_key(key) && !self.blocked.contains(key)
        });
        for service in StreamService::ALL {
            let entries: Vec<_> = self
                .active
                .iter()
                .filter(|(key, sub)| {
                    key.service == service
                        && (!desired.contains_key(key)
                            || (self.saturated
                                && needed_required
                                && !desired
                                    .get(key)
                                    .map_or(sub.required, |wanted| wanted.required)))
                })
                .take(COMMAND_KEYS)
                .map(|(_, sub)| sub.clone())
                .collect();
            if !entries.is_empty() {
                return Some(Command {
                    service: Some(service),
                    name: "UNSUBS",
                    entries,
                });
            }
        }
        if self.saturated {
            return None;
        }
        for required in [true, false] {
            if !required && needed_required {
                break;
            }
            for service in StreamService::ALL {
                if self
                    .service_retry
                    .get(&service)
                    .is_some_and(|retry| *retry > Instant::now())
                {
                    continue;
                }
                let entries: Vec<_> = desired
                    .iter()
                    .filter(|(key, sub)| {
                        key.service == service
                            && sub.required == required
                            && !self.active.contains_key(key)
                            && !self.blocked.contains(key)
                            && (required || !self.capacity_blocked.contains(key))
                    })
                    .take(self.batch_limit)
                    .map(|(_, sub)| sub.clone())
                    .collect();
                if !entries.is_empty() {
                    let name = if self.active.keys().any(|key| key.service == service) {
                        "ADD"
                    } else {
                        "SUBS"
                    };
                    return Some(Command {
                        service: Some(service),
                        name,
                        entries,
                    });
                }
            }
        }
        None
    }

    fn command_result(
        &mut self,
        command: Command,
        code: i64,
        shared: &Shared,
    ) -> Result<(), Fault> {
        if success(code) {
            if command.name == "UNSUBS" {
                let mut cache = shared.cache.write().expect("stream cache lock");
                for entry in command.entries {
                    let key = entry.key();
                    self.active.remove(&key);
                    cache.remove(&key);
                }
                self.saturated = false;
                self.capacity_blocked.clear();
            } else {
                for entry in command.entries {
                    self.attempts.remove(&entry.key());
                    self.active.insert(entry.key(), entry);
                }
            }
            return Ok(());
        }
        shared.emit(StreamEvent::CommandRejected {
            service: command.service,
            code,
        });
        if command.name == "UNSUBS" || matches!(code, 3 | 12 | 20 | 23 | 30) {
            return Err(Fault::Code(code));
        }
        let retry = if code == 11 {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(250)
        };
        if let Some(service) = command.service {
            self.service_retry.insert(service, Instant::now() + retry);
        }
        match code {
            11 => {}
            19 => {
                if command.entries.len() > 1 {
                    self.batch_limit = command.entries.len().div_ceil(2);
                } else if command.entries.iter().any(|entry| entry.required) {
                    self.saturated = true;
                } else {
                    self.capacity_blocked
                        .extend(command.entries.iter().map(Subscription::key));
                }
            }
            22 | 24 => {
                for entry in command.entries {
                    let key = entry.key();
                    let attempts = self.attempts.entry(key.clone()).or_default();
                    *attempts += 1;
                    if *attempts >= 3 {
                        self.blocked.insert(key);
                    }
                }
            }
            _ => self
                .blocked
                .extend(command.entries.iter().map(Subscription::key)),
        }
        Ok(())
    }

    async fn command(
        &mut self,
        service: Option<StreamService>,
        name: &str,
        parameters: Value,
        limit: Duration,
        control: &watch::Receiver<Control>,
        shared: &Shared,
    ) -> Result<i64, Fault> {
        self.request_id += 1;
        let id = self.request_id;
        let service = service.map_or("ADMIN", StreamService::wire);
        let message = self.request(service, name, id, parameters);
        timeout(limit, async {
            self.socket.send(message).await.map_err(|_| Fault::Socket)?;
            let mut tick = interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = tick.tick() => self.maintain(control, shared).await?,
                    frame = self.socket.next() => {
                        if let Some(code) = self.frame(frame, Some((service, name, id)), control, shared).await? {
                            return Ok(code);
                        }
                    }
                }
            }
        })
        .await
        .map_err(|_| Fault::Timeout)?
    }

    fn request(&self, service: &str, command: &str, id: u64, parameters: Value) -> Message {
        Message::Text(
            json!({"requests": [{
                "service": service,
                "command": command,
                "requestid": id.to_string(),
                "SchwabClientCustomerId": self.preferences.schwab_client_customer_id,
                "SchwabClientCorrelId": self.preferences.schwab_client_correl_id,
                "parameters": parameters,
            }]})
            .to_string()
            .into(),
        )
    }

    async fn close(&mut self) {
        if self.request_id > 0 {
            let id = self.request_id + 1;
            let logout = self.request("ADMIN", "LOGOUT", id, json!({}));
            let _ = timeout(Duration::from_millis(750), async {
                if self.socket.send(logout).await.is_err() {
                    return;
                }
                while let Some(Ok(frame)) = self.socket.next().await {
                    if matches!(frame, Message::Close(_)) || logout_response(&frame, id) {
                        return;
                    }
                }
            })
            .await;
        }
        let _ = timeout(Duration::from_secs(1), async {
            if self.socket.close(None).await.is_ok() {
                // Reading the peer's close prevents TCP from resetting a
                // connection with an unread reply to the last data command.
                while let Some(Ok(frame)) = self.socket.next().await {
                    if matches!(frame, Message::Close(_)) {
                        break;
                    }
                }
            }
        })
        .await;
    }

    async fn maintain(
        &mut self,
        control: &watch::Receiver<Control>,
        shared: &Shared,
    ) -> Result<(), Fault> {
        if self.last_frame.elapsed() >= Duration::from_secs(900)
            || self
                .pending_pong
                .is_some_and(|ping| ping.elapsed() >= Duration::from_secs(30))
        {
            return Err(Fault::Timeout);
        }
        if self.pending_pong.is_none() && self.last_ping.elapsed() >= Duration::from_secs(20) {
            let now = Instant::now();
            timeout(
                Duration::from_secs(2),
                self.socket.send(Message::Ping(vec![1].into())),
            )
            .await
            .map_err(|_| Fault::Timeout)?
            .map_err(|_| Fault::Socket)?;
            self.last_ping = now;
            self.pending_pong = Some(now);
        }
        let market = control.borrow().market;
        for feed in Feed::ALL {
            if !feed.is_open(market)
                || !self
                    .active
                    .values()
                    .any(|subscription| feed_for(subscription) == Some(feed))
            {
                self.freshness.remove(&feed);
                continue;
            }
            let (last, stale) = self
                .freshness
                .entry(feed)
                .or_insert((Instant::now(), false));
            if !*stale && last.elapsed() >= Duration::from_secs(60) {
                *stale = true;
                // Old, but kept: change frames carry only what moved, and
                // never repeat `delayed`.
                for quote in shared
                    .cache
                    .write()
                    .expect("stream cache lock")
                    .values_mut()
                    .filter(|quote| quote.feed == feed)
                {
                    quote.updated = None;
                }
                shared.emit(StreamEvent::FeedStale { feed });
            }
        }
        Ok(())
    }

    async fn frame(
        &mut self,
        frame: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
        expected: Option<(&str, &str, u64)>,
        control: &watch::Receiver<Control>,
        shared: &Shared,
    ) -> Result<Option<i64>, Fault> {
        let frame = frame.ok_or(Fault::Socket)?.map_err(|_| Fault::Socket)?;
        self.last_frame = Instant::now();
        let payload = match &frame {
            Message::Text(text) => text.as_bytes(),
            Message::Binary(bytes) => bytes,
            Message::Close(_) => return Err(Fault::Socket),
            Message::Ping(_) => {
                timeout(Duration::from_secs(2), self.socket.flush())
                    .await
                    .map_err(|_| Fault::Timeout)?
                    .map_err(|_| Fault::Socket)?;
                return Ok(None);
            }
            Message::Pong(bytes) => {
                if bytes.as_ref() == [1] {
                    self.pending_pong = None;
                }
                return Ok(None);
            }
            Message::Frame(_) => return Ok(None),
        };
        let Ok(root) = serde_json::from_slice::<Value>(payload) else {
            return Ok(None);
        };
        let mut matched = None;
        for response in items(&root, "response") {
            let content = response.get("content").unwrap_or(&Value::Null);
            if let Some(code) = number(content.get("code"))
                && expected.is_some_and(|(service, command, id)| {
                    matches_response(response, service, command, id)
                })
            {
                matched = Some(code);
            }
        }
        for notify in items(&root, "notify") {
            if let Some(timestamp_ms) = number(notify.get("heartbeat")) {
                shared.emit(StreamEvent::Heartbeat { timestamp_ms });
            }
            let code = number(notify.get("code"))
                .or_else(|| number(notify.get("content").and_then(|value| value.get("code"))));
            if let Some(code) = code {
                if matches!(code, 3 | 12 | 20 | 23 | 30) {
                    return Err(Fault::Code(code));
                }
                if !success(code) {
                    shared.emit(StreamEvent::CommandRejected {
                        service: None,
                        code,
                    });
                }
            }
        }
        if self.logged_in {
            self.data(&root, &control.borrow().desired, shared);
        }
        Ok(matched)
    }

    fn data(&mut self, root: &Value, desired: &Desired, shared: &Shared) {
        for data in items(root, "data") {
            let service = StreamService::ALL.into_iter().find(|service| {
                data.get("service").and_then(Value::as_str) == Some(service.wire())
            });
            let Some(service) = service else { continue };
            for content in items(data, "content") {
                if service == StreamService::AccountActivity && content.is_object() {
                    if desired
                        .values()
                        .any(|subscription| subscription.service == service)
                    {
                        self.activity(content, shared);
                    }
                    continue;
                }
                let symbol = content
                    .get("key")
                    .or_else(|| content.get("0"))
                    .and_then(Value::as_str);
                let Some(symbol) = symbol else { continue };
                let key = Key {
                    service,
                    normalized: normalized_stream_key(symbol),
                };
                let Some(subscription) = desired.get(&key) else {
                    continue;
                };
                let Some(feed) = feed_for(subscription) else {
                    continue;
                };
                let now = Instant::now();
                let mut cache = shared.cache.write().expect("stream cache lock");
                let quote = cache.entry(key).or_insert_with(|| StreamQuote {
                    service,
                    symbol: subscription.symbol.clone(),
                    delayed: None,
                    fields: BTreeMap::new(),
                    updated: None,
                    feed,
                });
                if let Some(delayed) = content
                    .get("delayed")
                    .and_then(Value::as_bool)
                    .or_else(|| data.get("delayed").and_then(Value::as_bool))
                {
                    quote.delayed = Some(delayed);
                }
                let Some(fields) = content.as_object() else {
                    continue;
                };
                let (bid, ask, quote_time, _) = service.bbo();
                let mut any = false;
                for (field, value) in fields {
                    let Ok(field) = field.parse::<u8>() else {
                        continue;
                    };
                    if value.is_null() || value.is_array() || value.is_object() {
                        continue;
                    }
                    quote.fields.insert(field, value.clone());
                    if field == bid || field == ask || field == quote_time {
                        quote.updated = Some(now);
                    }
                    any = true;
                }
                drop(cache);
                if any {
                    self.freshness.insert(feed, (now, false));
                    if self
                        .last_delivery
                        .is_none_or(|last| last.elapsed() >= Duration::from_secs(60))
                    {
                        self.delivering_since = Some(now);
                    }
                    self.last_delivery = Some(now);
                    shared.emit(StreamEvent::QuoteUpdated {
                        service,
                        symbol: subscription.symbol.clone(),
                    });
                }
            }
        }
    }

    fn activity(&mut self, content: &Value, shared: &Shared) {
        let sequence = number(content.get("seq"));
        if let Some(sequence) = sequence {
            if !self.activity_seen.insert(sequence) {
                return;
            }
            self.activity_order.push_back(sequence);
            if self.activity_order.len() > 4096
                && let Some(old) = self.activity_order.pop_front()
            {
                self.activity_seen.remove(&old);
            }
        }
        shared.emit(StreamEvent::AccountActivity { sequence });
    }
}

fn feed_for(subscription: &Subscription) -> Option<Feed> {
    match subscription.service {
        StreamService::Equities => Some(Feed::Equity),
        StreamService::Options => {
            let (root, _) = option_wire_parts(&subscription.symbol)?;
            let index = matches!(
                root,
                "SPX"
                    | "SPXO"
                    | "SPXW"
                    | "XSP"
                    | "NDX"
                    | "NDXP"
                    | "RUT"
                    | "RUTW"
                    | "VIX"
                    | "VIXW"
                    | "DJX"
                    | "OEX"
            );
            Some(if index {
                Feed::IndexOption
            } else {
                Feed::EquityOption
            })
        }
        StreamService::AccountActivity => None,
    }
}

fn items<'a>(root: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    root.get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn number(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn logout_response(frame: &Message, id: u64) -> bool {
    let bytes = match frame {
        Message::Text(text) => text.as_bytes(),
        Message::Binary(bytes) => bytes,
        _ => return false,
    };
    serde_json::from_slice::<Value>(bytes).is_ok_and(|root| {
        items(&root, "response").any(|response| matches_response(response, "ADMIN", "LOGOUT", id))
    })
}

fn matches_response(response: &Value, service: &str, command: &str, id: u64) -> bool {
    response.get("service").and_then(Value::as_str) == Some(service)
        && response.get("command").and_then(Value::as_str) == Some(command)
        && number(response.get("requestid")) == i64::try_from(id).ok()
}

fn success(code: i64) -> bool {
    matches!(code, 0 | 26..=29)
}
