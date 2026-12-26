//! Metrics are derived from finished spans and logs, so that those not stored
//! are still counted and code has one set of calls.
use std::{
    collections::BTreeMap,
    sync::{Arc, mpsc::SyncSender},
    time::Duration,
};

use opentelemetry::{
    KeyValue, Value,
    metrics::{Counter, Histogram, MeterProvider},
};
use opentelemetry_sdk::{
    error::OTelSdkResult,
    metrics::{
        PeriodicReader, SdkMeterProvider, Temporality,
        data::{AggregatedMetrics, MetricData, ResourceMetrics},
        exporter::PushMetricExporter,
    },
};

use super::{
    Stats,
    record::{LogRow, SpanRow, nanos},
    writer::{self, Message, PointRow},
};

const EVERY: Duration = Duration::from_secs(60);
const BOUNDS: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

pub(super) struct Instruments {
    server: Histogram<f64>,
    client: Histogram<f64>,
    job: Histogram<f64>,
    events: Counter<u64>,
}

/// A provider of its own, so nothing else reports into it.
pub(super) fn provider(
    sender: SyncSender<Message>,
    stats: Arc<Stats>,
) -> (SdkMeterProvider, Instruments) {
    let exporter = Exporter {
        sender,
        stats: stats.clone(),
    };
    let provider = SdkMeterProvider::builder()
        .with_reader(
            PeriodicReader::builder(exporter)
                .with_interval(EVERY)
                .build(),
        )
        .build();
    let meter = provider.meter("griddle");
    let seconds = |name: &'static str| {
        meter
            .f64_histogram(name)
            .with_unit("s")
            .with_boundaries(BOUNDS.to_vec())
            .build()
    };
    let instruments = Instruments {
        server: seconds("http.server.request.duration"),
        client: seconds("http.client.request.duration"),
        job: seconds("griddle.job.duration"),
        events: meter.u64_counter("griddle.events").build(),
    };
    // Callbacks stay registered once built.
    let lost = stats.clone();
    let _ = meter
        .u64_observable_counter("griddle.telemetry.dropped")
        .with_callback(move |observer| {
            for (reason, count) in lost.lost() {
                observer.observe(count, &[KeyValue::new("reason", reason)]);
            }
        })
        .build();
    let _ = meter
        .u64_observable_counter("griddle.telemetry.suppressed")
        .with_callback(move |observer| {
            for (reason, count) in stats.omitted() {
                observer.observe(count, &[KeyValue::new("reason", reason)]);
            }
        })
        .build();
    (provider, instruments)
}

impl Instruments {
    pub fn span(&self, span: &SpanRow) {
        let seconds = span.end_nanos.saturating_sub(span.start_nanos) as f64 / 1e9;
        let (histogram, keys): (_, &[&str]) = match (span.kind, span.name.as_str()) {
            ("server", _) => (
                &self.server,
                &[
                    "http.request.method",
                    "http.route",
                    "http.response.status_code",
                    "error.type",
                ],
            ),
            ("client", _) => (
                &self.client,
                &[
                    "http.request.method",
                    "url.template",
                    "http.response.status_code",
                    "error.type",
                ],
            ),
            (_, "job.run") => (
                &self.job,
                &[
                    "griddle.job.name",
                    "griddle.job.trigger",
                    "griddle.job.outcome",
                ],
            ),
            _ => return,
        };
        let attributes: Vec<_> = keys
            .iter()
            .filter_map(|key| {
                let value: Value = match span.attributes.get(*key)? {
                    griddle_api::TelemetryValue::Bool(value) => (*value).into(),
                    griddle_api::TelemetryValue::Int(value) => (*value).into(),
                    griddle_api::TelemetryValue::Float(value) => (*value).into(),
                    griddle_api::TelemetryValue::Text(value) => value.clone().into(),
                };
                Some(KeyValue::new(*key, value))
            })
            .collect();
        histogram.record(seconds, &attributes);
    }

    pub fn event(&self, log: &LogRow) {
        self.events.add(
            1,
            &[
                KeyValue::new("event.name", log.event.clone()),
                KeyValue::new("severity", super::level_name(log.level)),
            ],
        );
    }
}

struct Exporter {
    sender: SyncSender<Message>,
    stats: Arc<Stats>,
}

impl PushMetricExporter for Exporter {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        let points = points(metrics);
        if !points.is_empty() {
            writer::offer(&self.sender, &self.stats, Message::Points(points));
        }
        Ok(())
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        // A series that did nothing writes nothing.
        Temporality::Delta
    }
}

fn points(metrics: &ResourceMetrics) -> Vec<PointRow> {
    let mut rows = Vec::new();
    for metric in metrics.scope_metrics().flat_map(|scope| scope.metrics()) {
        let row = |attributes: BTreeMap<String, serde_json::Value>| PointRow {
            name: metric.name().to_owned(),
            unit: metric.unit().to_owned(),
            kind: "sum",
            bounds: None,
            attributes: json(&attributes),
            start_nanos: 0,
            time_nanos: 0,
            count: 0,
            sum: 0.0,
            min: None,
            max: None,
            buckets: None,
        };
        match metric.data() {
            AggregatedMetrics::F64(MetricData::Histogram(histogram)) => {
                for point in histogram.data_points().filter(|point| point.count() > 0) {
                    rows.push(PointRow {
                        kind: "histogram",
                        bounds: Some(json(&point.bounds().collect::<Vec<_>>())),
                        start_nanos: nanos(histogram.start_time()),
                        time_nanos: nanos(histogram.time()),
                        count: point.count() as i64,
                        sum: point.sum(),
                        min: point.min(),
                        max: point.max(),
                        buckets: Some(json(&point.bucket_counts().collect::<Vec<_>>())),
                        ..row(attributes(point.attributes()))
                    });
                }
            }
            AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                for point in sum.data_points().filter(|point| point.value() > 0) {
                    rows.push(PointRow {
                        start_nanos: nanos(sum.start_time()),
                        time_nanos: nanos(sum.time()),
                        count: point.value() as i64,
                        sum: point.value() as f64,
                        ..row(attributes(point.attributes()))
                    });
                }
            }
            _ => {}
        }
    }
    rows
}

/// Keys in order, so one series is always written the same way. The values are
/// of cleaned attributes or of fixed names, kept with their JSON types.
fn attributes<'a>(
    attributes: impl Iterator<Item = &'a KeyValue>,
) -> BTreeMap<String, serde_json::Value> {
    attributes
        .map(|attribute| {
            let value = match &attribute.value {
                Value::Bool(value) => (*value).into(),
                Value::I64(value) => (*value).into(),
                other => other.to_string().into(),
            };
            (attribute.key.to_string(), value)
        })
        .collect()
}

fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
}
