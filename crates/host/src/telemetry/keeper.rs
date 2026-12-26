//! What is worth storing. A trace's spans are held until the root ends, so that
//! the many quick polls that went well are dropped as a whole, and a warning or
//! error that says the same as one just stored is counted instead. A trace a
//! caller named keeps all its logs, and verbose keeps everything.
//!
//! The caller passes the time in.
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use griddle_api::TelemetryLevel;

use super::record::{LogRow, SpanRow};

/// A routine trace that took this long is kept.
const SLOW_NANOS: i64 = 2_000_000_000;
/// How long a trace waits for its root to end before it is stored anyway.
const HOLD: Duration = Duration::from_secs(30);
/// Spans held at once; beyond that the oldest trace is stored.
const HELD_SPANS: usize = 4_096;
/// How long a repeat is left out, and a decision remembered for late spans.
const MEMORY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Keeper {
    /// Spans whose root has not ended, by trace.
    held: HashMap<String, Held>,
    held_spans: usize,
    /// Whether an ended span was kept, by span ID, for those that end after it.
    decided: HashMap<String, (bool, Instant)>,
    /// Traces with a stored log.
    logged: HashMap<String, Instant>,
    /// Traces stored before their root ended.
    forced: HashMap<String, Instant>,
    /// When each distinct warning or error was last stored.
    repeats: HashMap<String, Instant>,
    /// Traces that joined a caller's, with when one was last heard of.
    joined: HashMap<String, Instant>,
    /// Spans and logs left out since the caller last took the counts.
    pub routine: u64,
    pub repeated: u64,
}

struct Held {
    since: Instant,
    spans: Vec<SpanRow>,
}

impl Keeper {
    /// The spans to store now that `span` has ended.
    pub fn span(&mut self, span: SpanRow, now: Instant) -> Vec<SpanRow> {
        let decision = if span.local_root {
            Some(
                span.verbose
                    || !span.flag("griddle.routine")
                    || span.end_nanos.saturating_sub(span.start_nanos) >= SLOW_NANOS
                    || self.logged.contains_key(&span.trace_id)
                    || self.forced.contains_key(&span.trace_id),
            )
        } else if span.verbose {
            Some(true)
        } else {
            span.parent_span_id
                .as_ref()
                .and_then(|parent| self.decided.get(parent))
                .map(|(kept, _)| *kept)
        };
        match decision {
            Some(kept) => self.settle(span, kept, now),
            None => self.hold(span, now),
        }
    }

    /// Notes that `trace` is one a caller asked to follow.
    pub fn join(&mut self, trace: String, now: Instant) {
        self.joined.insert(trace, now);
    }

    /// Whether to store `log`.
    pub fn log(&mut self, log: &LogRow, now: Instant) -> bool {
        let joined = log
            .trace_id
            .as_ref()
            .and_then(|trace| self.joined.get_mut(trace))
            .map(|heard| *heard = now)
            .is_some();
        // A change of state is never a repeat: the one after it would mislead.
        let may_repeat = log.level >= TelemetryLevel::Warning;
        if may_repeat && !joined && !log.verbose {
            let key = format!(
                "{}\n{}\n{}\n{}",
                log.severity,
                log.event,
                log.body,
                serde_json::to_string(&log.attributes).unwrap_or_default()
            );
            if self
                .repeats
                .get(&key)
                .is_some_and(|stored| now.saturating_duration_since(*stored) < MEMORY)
            {
                self.repeated += 1;
                return false;
            }
            self.repeats.insert(key, now);
        }
        if let Some(trace) = &log.trace_id {
            self.logged.insert(trace.clone(), now);
        }
        true
    }

    /// The spans of traces that have waited long enough.
    pub fn tick(&mut self, now: Instant) -> Vec<SpanRow> {
        let fresh = |at: &Instant| now.saturating_duration_since(*at) < MEMORY;
        self.decided.retain(|_, (_, at)| fresh(at));
        self.logged.retain(|_, at| fresh(at));
        self.forced.retain(|_, at| fresh(at));
        self.repeats.retain(|_, at| fresh(at));
        self.joined.retain(|_, at| fresh(at));
        let due: Vec<_> = self
            .held
            .iter()
            .filter(|(_, held)| now.saturating_duration_since(held.since) >= HOLD)
            .map(|(trace, _)| trace.clone())
            .collect();
        due.iter()
            .flat_map(|trace| self.force(trace, now))
            .collect()
    }

    /// Everything still held, for a host that is stopping.
    pub fn drain(&mut self) -> Vec<SpanRow> {
        self.held_spans = 0;
        self.held.drain().flat_map(|(_, held)| held.spans).collect()
    }

    /// Keeps or drops `span` and the held spans below it.
    fn settle(&mut self, span: SpanRow, kept: bool, now: Instant) -> Vec<SpanRow> {
        let trace = span.trace_id.clone();
        let mut below = HashSet::from([span.span_id.clone()]);
        let mut settled = vec![span];
        if let Some(held) = self.held.get_mut(&trace) {
            loop {
                let (found, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut held.spans)
                    .into_iter()
                    .partition(|span| {
                        span.parent_span_id
                            .as_ref()
                            .is_some_and(|parent| below.contains(parent))
                    });
                held.spans = rest;
                if found.is_empty() {
                    break;
                }
                self.held_spans -= found.len();
                below.extend(found.iter().map(|span| span.span_id.clone()));
                settled.extend(found);
            }
            if held.spans.is_empty() {
                self.held.remove(&trace);
            }
        }
        for span in &settled {
            self.decided.insert(span.span_id.clone(), (kept, now));
        }
        if !kept {
            self.routine += settled.len() as u64;
            settled.clear();
        }
        settled
    }

    fn hold(&mut self, span: SpanRow, now: Instant) -> Vec<SpanRow> {
        self.held
            .entry(span.trace_id.clone())
            .or_insert_with(|| Held {
                since: now,
                spans: Vec::new(),
            })
            .spans
            .push(span);
        self.held_spans += 1;
        let mut written = Vec::new();
        while self.held_spans > HELD_SPANS {
            let Some(oldest) = self
                .held
                .iter()
                .min_by_key(|(_, held)| held.since)
                .map(|(trace, _)| trace.clone())
            else {
                break;
            };
            written.extend(self.force(&oldest, now));
        }
        written
    }

    /// Stores a trace without waiting for its root.
    fn force(&mut self, trace: &str, now: Instant) -> Vec<SpanRow> {
        let Some(held) = self.held.remove(trace) else {
            return Vec::new();
        };
        self.held_spans -= held.spans.len();
        self.forced.insert(trace.to_owned(), now);
        for span in &held.spans {
            self.decided.insert(span.span_id.clone(), (true, now));
        }
        held.spans
    }
}

#[cfg(test)]
mod tests {
    use griddle_api::TelemetryValue;

    use super::*;

    const MILLIS: i64 = 1_000_000;

    /// Span `id` of `trace`, under `parent`, having taken `millis`.
    fn span(trace: &str, id: &str, parent: Option<&str>, millis: i64) -> SpanRow {
        SpanRow {
            trace_id: trace.into(),
            span_id: id.into(),
            parent_span_id: parent.map(Into::into),
            local_root: parent.is_none(),
            name: id.into(),
            kind: "internal",
            target: "griddle_host".into(),
            start_nanos: 0,
            end_nanos: millis * MILLIS,
            status: "unset",
            attributes: Default::default(),
            verbose: false,
        }
    }

    fn routine(mut span: SpanRow) -> SpanRow {
        span.attributes
            .insert("griddle.routine".into(), TelemetryValue::Bool(true));
        span
    }

    fn log(trace: &str, order: &str) -> LogRow {
        LogRow {
            time_nanos: 0,
            severity: 13,
            level: TelemetryLevel::Warning,
            event: "broker.request.failed".into(),
            target: "griddle_schwab::rest".into(),
            body: "A Schwab request failed".into(),
            trace_id: Some(trace.into()),
            span_id: None,
            attributes: [(
                "griddle.order.id".to_owned(),
                TelemetryValue::Text(order.into()),
            )]
            .into(),
            verbose: false,
        }
    }

    fn ids(spans: &[SpanRow]) -> Vec<&str> {
        let mut ids: Vec<_> = spans.iter().map(|span| span.span_id.as_str()).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn only_a_quick_routine_trace_without_a_log_is_dropped() {
        let (mut keeper, now) = (Keeper::default(), Instant::now());
        assert!(
            keeper
                .span(span("a", "child", Some("root"), 1), now)
                .is_empty()
        );
        assert!(
            keeper
                .span(routine(span("a", "root", None, 5)), now)
                .is_empty()
        );
        assert_eq!(keeper.routine, 2);

        keeper.span(span("slow", "c", Some("r"), 1), now);
        let kept = keeper.span(routine(span("slow", "r", None, 2_000)), now);
        assert_eq!(ids(&kept), ["c", "r"]);

        keeper.span(span("warned", "c2", Some("r2"), 1), now);
        assert!(keeper.log(&log("warned", "one"), now));
        let kept = keeper.span(routine(span("warned", "r2", None, 5)), now);
        assert_eq!(ids(&kept), ["c2", "r2"]);

        let kept = keeper.span(span("cli", "r3", None, 5), now);
        assert_eq!(ids(&kept), ["r3"]);

        let mut verbose = routine(span("all", "r4", None, 5));
        verbose.verbose = true;
        assert_eq!(ids(&keeper.span(verbose, now)), ["r4"]);
        assert_eq!(keeper.routine, 2);
    }

    #[test]
    fn a_change_of_state_is_never_left_out() {
        let (mut keeper, now) = (Keeper::default(), Instant::now());
        for event in [
            "stream.connected",
            "stream.disconnected",
            "stream.connected",
        ] {
            let state = LogRow {
                severity: 9,
                level: TelemetryLevel::Status,
                event: event.into(),
                body: event.into(),
                trace_id: None,
                attributes: Default::default(),
                ..log("", "")
            };
            assert!(keeper.log(&state, now), "{event}");
        }
        assert_eq!(keeper.repeated, 0);
    }

    #[test]
    fn a_callers_trace_keeps_every_log_until_it_has_been_quiet_a_minute() {
        let (mut keeper, start) = (Keeper::default(), Instant::now());
        let at = |seconds| start + Duration::from_secs(seconds);
        assert!(keeper.log(&log("page", "one"), at(0)));
        keeper.join("command".into(), at(1));
        assert!(keeper.log(&log("command", "one"), at(1)));
        assert!(keeper.log(&log("command", "one"), at(2)));
        assert!(!keeper.log(&log("page", "one"), at(3)));
        keeper.tick(at(62));
        assert!(keeper.log(&log("command", "two"), at(62)));
        assert!(!keeper.log(&log("command", "two"), at(63)));
    }

    #[test]
    fn a_repeat_is_stored_once_a_minute_and_other_orders_are_not_repeats() {
        let (mut keeper, began) = (Keeper::default(), Instant::now());
        let at = |seconds| began + Duration::from_secs(seconds);
        assert!(keeper.log(&log("a", "one"), at(0)));
        assert!(!keeper.log(&log("b", "one"), at(3)));
        assert!(!keeper.log(&log("c", "one"), at(59)));
        assert!(keeper.log(&log("d", "two"), at(59)));
        assert!(keeper.log(&log("e", "one"), at(60)));
        assert_eq!(keeper.repeated, 2);
        // A repeat does not keep its routine trace.
        assert!(!keeper.log(&log("f", "one"), at(61)));
        assert!(
            keeper
                .span(routine(span("f", "root", None, 5)), at(61))
                .is_empty()
        );
        let mut verbose = log("g", "one");
        verbose.verbose = true;
        assert!(keeper.log(&verbose, at(61)));
    }

    #[test]
    fn a_trace_that_waits_is_stored_and_what_ends_later_follows_it() {
        let (mut keeper, began) = (Keeper::default(), Instant::now());
        let at = |seconds| began + Duration::from_secs(seconds);
        keeper.span(span("a", "child", Some("root"), 1), at(0));
        assert!(keeper.tick(at(29)).is_empty());
        assert_eq!(ids(&keeper.tick(at(30))), ["child"]);
        let kept = keeper.span(routine(span("a", "root", None, 5)), at(31));
        assert_eq!(ids(&kept), ["root"]);

        // A span that ends after its root follows the root's fate.
        let root = keeper.span(routine(span("b", "gone", None, 5)), at(31));
        assert!(root.is_empty());
        assert!(
            keeper
                .span(span("b", "late", Some("gone"), 1), at(32))
                .is_empty()
        );
        keeper.span(span("c", "kept", None, 5), at(31));
        let late = keeper.span(span("c", "after", Some("kept"), 1), at(32));
        assert_eq!(ids(&late), ["after"]);
    }

    #[test]
    fn past_the_limit_the_oldest_trace_is_stored() {
        let (mut keeper, began) = (Keeper::default(), Instant::now());
        assert!(
            keeper
                .span(span("old", "first", Some("r"), 1), began)
                .is_empty()
        );
        let later = began + Duration::from_secs(1);
        let written: Vec<_> = (0..HELD_SPANS)
            .flat_map(|index| keeper.span(span("new", &index.to_string(), Some("r2"), 1), later))
            .collect();
        assert_eq!(ids(&written), ["first"]);
        assert_eq!(keeper.drain().len(), HELD_SPANS);
    }
}
