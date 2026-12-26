CREATE TABLE runs (              -- OTel resource: one per host process
    id INTEGER PRIMARY KEY,
    started_unix_nano INTEGER NOT NULL,
    resource TEXT NOT NULL       -- service.name, service.version, service.instance.id, process.pid, griddle.live_orders
);
CREATE TABLE spans (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    trace_id TEXT NOT NULL,
    span_id TEXT NOT NULL,
    parent_span_id TEXT,
    local_root INTEGER NOT NULL, -- no parent, or a remote one
    name TEXT NOT NULL,
    kind TEXT NOT NULL,          -- internal, server, client
    target TEXT NOT NULL,
    start_unix_nano INTEGER NOT NULL,
    end_unix_nano INTEGER NOT NULL,
    status TEXT NOT NULL,        -- unset, ok, error
    attributes TEXT NOT NULL
);
CREATE INDEX spans_time ON spans(start_unix_nano);
CREATE INDEX spans_trace ON spans(trace_id);
CREATE TABLE logs (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    time_unix_nano INTEGER NOT NULL,
    severity_number INTEGER NOT NULL,
    severity_text TEXT NOT NULL,
    event_name TEXT NOT NULL,
    target TEXT NOT NULL,
    body TEXT NOT NULL,
    trace_id TEXT,
    span_id TEXT,
    attributes TEXT NOT NULL
);
CREATE INDEX logs_time ON logs(time_unix_nano);
CREATE INDEX logs_trace ON logs(trace_id) WHERE trace_id IS NOT NULL;
CREATE TABLE metric_series (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    unit TEXT NOT NULL,
    kind TEXT NOT NULL,          -- sum, histogram
    bounds TEXT,                 -- histogram bounds, JSON
    attributes TEXT NOT NULL,
    UNIQUE(run_id, name, attributes)
);
CREATE TABLE metric_points (     -- delta temporality
    series_id INTEGER NOT NULL,
    start_unix_nano INTEGER NOT NULL,
    time_unix_nano INTEGER NOT NULL,
    count INTEGER NOT NULL,
    sum REAL NOT NULL,
    min REAL,
    max REAL,
    buckets TEXT
);
CREATE INDEX metric_points_series ON metric_points(series_id, time_unix_nano);
CREATE INDEX metric_points_time ON metric_points(time_unix_nano);
PRAGMA user_version = 1;
