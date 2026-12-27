//! SQLite schema. Times are Unix seconds. Connection collections and options
//! use JSON. Deployments retain the public fingerprint after key deletion.
//!
//! Hash the entire bearer token with SHA-256. A pause dates from the first
//! unconfirmed target change. Platform secret names are ordered JSON and identify
//! separately sealed fields. Tool calls retain sealed arguments but no output or
//! foreign keys to deletable profiles.
//!
//! user_version counts from 1: TABLES are the tables of version 1 and never change, and STEPS[n]
//! turns version n + 1 into n + 2. To change the schema, append a step. A new database runs the
//! same steps, because a restore compares the stored CREATE text of a backup with a database
//! created here. All missing steps run in one transaction, which cannot turn foreign keys off.
//! Steps are not undone, and never edited once released: an older app refuses the database and its
//! backups. A new column also changes the content fingerprint of the rows it is added to, so a
//! computer that has some uploads one more cloud backup. A new table does the same everywhere.
//!
//! A read-only key never operates a desktop, since typing can open a terminal.

pub(super) const VERSION: i64 = 1 + STEPS.len() as i64;

pub(super) const STEPS: &[&str] = &[
    "ALTER TABLE access_keys ADD COLUMN desktop TEXT NOT NULL DEFAULT 'none'
    CHECK (desktop IN ('none', 'view') OR desktop = 'control' AND tier = 'full');",
    "CREATE TABLE costs (id TEXT PRIMARY KEY, entry BLOB NOT NULL, updated_at INTEGER NOT NULL);",
];

pub(super) const TABLES: &str = "
CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL
);
CREATE TABLE secrets (
    record_type TEXT,
    record_id TEXT,
    field TEXT,
    blob BLOB NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (record_type, record_id, field)
);
CREATE TABLE keys (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    algorithm TEXT NOT NULL,
    public_openssh TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE connections (
    id TEXT PRIMARY KEY,
    revision INTEGER NOT NULL,
    name TEXT NOT NULL,
    host TEXT NOT NULL,
    port INTEGER NOT NULL,
    user TEXT NOT NULL,
    auth TEXT NOT NULL,
    jump TEXT NOT NULL,
    proxy TEXT NOT NULL,
    known_hosts TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    group_id TEXT,
    notes TEXT NOT NULL DEFAULT '',
    incomplete TEXT NOT NULL DEFAULT '[]',
    tags TEXT NOT NULL DEFAULT '[]',
    favorite INTEGER NOT NULL DEFAULT 0,
    last_used_at INTEGER,
    edit_version INTEGER NOT NULL DEFAULT 0,
    options TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE trusted_host_keys (
    host TEXT,
    port INTEGER,
    algorithm TEXT NOT NULL,
    key TEXT,
    fingerprint TEXT NOT NULL,
    added_at INTEGER NOT NULL,
    PRIMARY KEY (host, port, key)
);
CREATE TABLE key_deployments (
    id TEXT PRIMARY KEY,
    connection TEXT NOT NULL,
    key TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    target_host TEXT NOT NULL,
    target_port INTEGER NOT NULL,
    user TEXT NOT NULL,
    revision INTEGER NOT NULL,
    write TEXT NOT NULL,
    verify TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    line TEXT,
    revoke TEXT
);
CREATE TABLE connection_groups (
    id TEXT PRIMARY KEY,
    parent TEXT,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE forwards (
    id TEXT PRIMARY KEY,
    connection TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    bind TEXT NOT NULL,
    port INTEGER NOT NULL,
    target_host TEXT NOT NULL,
    target_port INTEGER NOT NULL,
    auto_start INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE commands (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    line BLOB NOT NULL
);
CREATE TABLE recent_paths (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    connection TEXT NOT NULL,
    folder INTEGER NOT NULL,
    used_at INTEGER NOT NULL,
    path BLOB NOT NULL
);
CREATE TABLE access_keys (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32),
    prefix TEXT NOT NULL CHECK (length(prefix) = 8),
    tier TEXT NOT NULL CHECK (tier IN ('read_only', 'full')),
    scope TEXT NOT NULL,
    expires_at INTEGER,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER,
    paused_at INTEGER,
    last_used_at INTEGER,
    max_concurrent INTEGER NOT NULL DEFAULT 4 CHECK (max_concurrent > 0),
    updated_at INTEGER NOT NULL
);
CREATE TABLE access_key_pauses (
    key_id TEXT NOT NULL REFERENCES access_keys(id) ON DELETE CASCADE,
    connection_id TEXT NOT NULL REFERENCES connections(id) ON DELETE CASCADE,
    since INTEGER NOT NULL,
    PRIMARY KEY(key_id, connection_id)
);
CREATE TABLE audit_key (
    vault_id TEXT PRIMARY KEY NOT NULL,
    public BLOB NOT NULL CHECK (length(public) = 32)
);
CREATE TABLE tool_calls (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    at INTEGER NOT NULL,
    key_id TEXT,
    connection_id TEXT,
    tool TEXT NOT NULL,
    args BLOB,
    result TEXT NOT NULL CHECK (result IN ('completed', 'denied', 'timed_out', 'cancelled', 'remote_state_unknown', 'failed')),
    error TEXT,
    exit_code INTEGER,
    duration_ms INTEGER NOT NULL,
    out_bytes INTEGER NOT NULL
);
CREATE TABLE platform_secrets (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    platform TEXT NOT NULL CHECK (platform IN ('cloudflare', 'aws', 'spaceship', 'github', 'other')),
    note TEXT NOT NULL,
    vars TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    last_used_at INTEGER
);
CREATE TABLE access_key_secrets (
    key_id TEXT NOT NULL REFERENCES access_keys(id) ON DELETE CASCADE,
    secret_id TEXT NOT NULL REFERENCES platform_secrets(id) ON DELETE CASCADE,
    PRIMARY KEY (key_id, secret_id)
);
CREATE TABLE host_info (
    connection TEXT PRIMARY KEY,
    sealed BLOB NOT NULL,
    at INTEGER NOT NULL
);
CREATE TABLE bench_results (
    id INTEGER PRIMARY KEY,
    connection TEXT NOT NULL,
    at INTEGER NOT NULL,
    version INTEGER NOT NULL,
    sealed BLOB NOT NULL
);
";
