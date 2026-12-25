CREATE TABLE previews (
    id TEXT PRIMARY KEY NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE order_intents (
    id TEXT PRIMARY KEY NOT NULL,
    preview_id TEXT NOT NULL UNIQUE REFERENCES previews(id),
    idempotency_key TEXT NOT NULL UNIQUE,
    phase TEXT NOT NULL,
    state TEXT NOT NULL,
    account TEXT,
    cancel_state TEXT
);
CREATE TABLE order_history (
    id TEXT PRIMARY KEY NOT NULL,
    entered_at INTEGER NOT NULL,
    terminal INTEGER NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX history_time ON order_history(entered_at DESC, id);
CREATE TABLE broker_links (
    account TEXT NOT NULL,
    broker_id INTEGER NOT NULL CHECK(broker_id > 0),
    order_id TEXT NOT NULL UNIQUE REFERENCES order_history(id),
    PRIMARY KEY(account, broker_id)
);
CREATE TABLE fills (
    order_id TEXT NOT NULL REFERENCES order_history(id),
    sequence INTEGER NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY(order_id, sequence)
);
CREATE TABLE strategy_groups (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    account TEXT NOT NULL,
    symbol TEXT NOT NULL
);
CREATE TABLE position_keys (
    account TEXT NOT NULL,
    symbol TEXT NOT NULL,
    id TEXT NOT NULL UNIQUE,
    PRIMARY KEY(account, symbol)
);
CREATE TABLE strategy_members (
    group_id TEXT NOT NULL REFERENCES strategy_groups(id) ON DELETE CASCADE,
    position_id TEXT PRIMARY KEY NOT NULL REFERENCES position_keys(id),
    sequence INTEGER NOT NULL
);
PRAGMA user_version = 1;
