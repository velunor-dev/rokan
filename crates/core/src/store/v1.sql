-- A database written by schema version 1, with rows in every table. Test data only, never change it:
-- the upgrade tests start from it, and its CREATE statements are the ones databases in use hold.
-- Vault id 42, stored root key 32 bytes of 0x07. Access keys rk_fullkey0-first-version (granted
-- fixture-secret) and rk_readkey0-first-version (paused for the only connection).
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
INSERT INTO meta VALUES ('format_version', x'0001');
INSERT INTO meta VALUES ('vault_id', x'0000000000000000000000000000002a');
INSERT INTO meta VALUES ('root_key_id', x'014d2476d904131fd6a21ba535b53318');
INSERT INTO secrets VALUES ('key', '4bbacfca-e82a-4819-abde-10ef32e0a53d', 'private', x'016b7fc8b791e2f552fb37eb926d470e701e6d9bc06d1af82a5c2a57a645c10e5ec26f1d4311eb47b1d2128a97a00ba50df5d02a985f69e3957d71ac419f851fc0227d397e5a3779e73f0df9c7a58e4759010b9d1e7651caaf50891bc448fb2aecc539f3ef37dc9f359ef4768326e71dfbd4ac8b851d8efa59695bbbe928536fd4091c3870db3038f035f2ac3f80f0a9b36ef354322739e5ca4b0e1d8fa7f8fba0014e1c8443286c73df94b08ab079388807dd226e82a5cfa4545690c01525d27e71bd67c67b900dabb8a491f2dc6ef12a9dcfa4b8beecaf89d2dc50d13d62e509818dafc588d27f28950f2adc70755a86e21d0ac54bc5582992d4625b39f8e362065ec31f01d0318788772e167177de3cbab74fd7d120b36ecff13fa7fd07800084b02aba9c7772471a651bc150a4ec448bf4a32a918d6812f16a9e654581183b461a50feef7b6e19ec741ab4eb0da765fb736d8322d1b891494be83ac778d6ffb4a34ccb5d806d6cede167f9e7985a8df1c79eff5a094ed840296d97b8aa7b2d35a168dd7cd88e497d17769d1600325fa52332e1f081496f2ba5a1b71488b2dec9540587401854fe039560', 1798100956);
INSERT INTO secrets VALUES ('connection', 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', 'password', x'01a0a616afacafcd18395a3d6a7589e48cbc3e7a8e51726de255210ebc1eb9e08ccd54d674ebb7dabba372acc58324a018544414e1892556f9', 1798100956);
INSERT INTO secrets VALUES ('platform-secret', '73d4c381-047f-4e78-87f7-9377b8bf44a9', 'TOKEN', x'01776f4585d42a3a526cdff7f94897766d10dfdf34911c99a0c26e2bd39f9746b861f64e13973d5e1fb0e93e78b1fa1bee00121c9673', 1798100956);
INSERT INTO keys VALUES ('4bbacfca-e82a-4819-abde-10ef32e0a53d', 'Fixture SSH', 'ssh-ed25519', 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIO1JKMYo0cLG6ukDOJBZlWEpWSc6XGP5NjbBRhSshzfR', 'SHA256:zbv/nU7iZdO0fB0DalMI70dP6/yFD8sctXvvW4+OokY', 1798100956, 1798100956);
INSERT INTO connections VALUES ('c40814c8-d339-43ee-bbeb-354b2a1c49e5', 2, 'Fixture', 'fixture.example', 2222, 'root', '[{"Key":"4bbacfca-e82a-4819-abde-10ef32e0a53d"},"Password"]', '[]', 'null', 'null', 1798100956, 1798100956, '9f73690a-62a3-4764-9448-657d9b120c1d', '', '[]', '[]', 0, NULL, 3, '{"keepalive":15,"startup":"","encoding":"UTF-8","forward_agent":false,"shell_integration":false,"keep":false}');
INSERT INTO trusted_host_keys VALUES ('fixture.example', 22, 'ssh-ed25519', 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIO1JKMYo0cLG6ukDOJBZlWEpWSc6XGP5NjbBRhSshzfR', 'SHA256:zbv/nU7iZdO0fB0DalMI70dP6/yFD8sctXvvW4+OokY', 1798100956);
INSERT INTO key_deployments VALUES ('00000000-0000-0000-0000-000000000001', 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', '4bbacfca-e82a-4819-abde-10ef32e0a53d', 'SHA256:zbv/nU7iZdO0fB0DalMI70dP6/yFD8sctXvvW4+OokY', 'fixture.example', 22, 'root', 1, '"Pending"', '"NotRun"', 100, NULL, NULL);
INSERT INTO connection_groups VALUES ('9f73690a-62a3-4764-9448-657d9b120c1d', NULL, 'Fixture group', 1798100956, 1798100956);
INSERT INTO forwards VALUES ('ad3e722f-e8e3-4d36-83de-4d6e55b60afa', 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', 'Fixture forward', 'local', '127.0.0.1', 8080, '127.0.0.1', 80, 0, 1798100956, 1798100956);
INSERT INTO commands VALUES (1, 'a4c37c31-e937-4ea5-a0c8-8f55d226c563', x'0136743ae2189ebff5ea7ce5646a95ed91cbad6cf2a907a769c7aaa7365f66fb4ed61a038bf99387e225d160be62d3a366314c1da6');
INSERT INTO recent_paths VALUES (1, 'cf2ab8a2-6f1f-4c90-b8ba-e4fed4237fa8', 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', 1, 1798100956, x'01db1696c1fc4891085a45c2356a59e9600d5427f6d3e983205f3d48993a012bc73f8bdf7e542b7af0909ffb108668e00367f5c9d2');
INSERT INTO access_keys VALUES ('1ee0a95b-7f31-421e-bfd3-f57443a4bdd2', 'Full', x'55fea98d1445eaec7765ec030984a803fd66b0f8ed0b06b8ee85d5a80b2213c5', 'fullkey0', 'full', '{"Connections":["c40814c8-d339-43ee-bbeb-354b2a1c49e5"]}', NULL, 1798100956, NULL, NULL, 123, 4, 1798100956);
INSERT INTO access_keys VALUES ('e6bb0ed4-a7b7-4775-8d21-04a5373a5079', 'Read only', x'14803b4dc4bfd4c1632b6c38453ac109233fb6bff984e06293702f3917e8b185', 'readkey0', 'read_only', '{"Groups":["9f73690a-62a3-4764-9448-657d9b120c1d"]}', NULL, 1798100956, NULL, NULL, NULL, 4, 1798100956);
INSERT INTO access_key_pauses VALUES ('e6bb0ed4-a7b7-4775-8d21-04a5373a5079', 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', 1798100956);
INSERT INTO audit_key VALUES ('00000000-0000-0000-0000-00000000002a', x'06ea651a4072733eeff1c429697099d047bd3095865b903b65a40ac0d8e5fd24');
INSERT INTO tool_calls VALUES (1, '00000000-0000-0000-0000-000000000002', 123, '1ee0a95b-7f31-421e-bfd3-f57443a4bdd2', 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', 'exec', x'011e31931cc4ce8bb25e87e170273b9aa5769e4011043539300170e220ed43eb29af405e1e4a02977030aa8b459c937b1fdd7686366f3399d282df376c85b0e497608c7ca021eea81ae9d28bca25b00e41e0ece05643401cb688f5f0d4dd0eab160558', 'completed', NULL, 0, 17, 99);
INSERT INTO platform_secrets VALUES ('73d4c381-047f-4e78-87f7-9377b8bf44a9', 'fixture-secret', 'github', '', '["TOKEN"]', 1798100956, 1798100956, NULL);
INSERT INTO access_key_secrets VALUES ('1ee0a95b-7f31-421e-bfd3-f57443a4bdd2', '73d4c381-047f-4e78-87f7-9377b8bf44a9');
INSERT INTO host_info VALUES ('c40814c8-d339-43ee-bbeb-354b2a1c49e5', x'01376a55b4b06891bc9e70a9e6d0c09df693b0cfabc1c31362bd437281d29c6ce570cce9461f076cfe9e7953d4f739583b456741020b60aa8ea81d04b8fcfe6da359a4790bc31a80cb2ed6bf641ddd75b3e7a579967a617458e6d4c1ba442d9dcea2e39055454c', 1798100956);
INSERT INTO bench_results VALUES (1, 'c40814c8-d339-43ee-bbeb-354b2a1c49e5', 123, 0, x'01e13a4aeee7113c586d6bbc1925d12801412165d7bd70d9b9b1fb374391015394ddbe6abcfbc61a4d9d9004a9a60997585e86cf97bf5000e63ed1489ed885578b222030a2338def4c0ec8d3f9df49e1a9e13abfc2ec08301ea2aabbc02271a17ee7d19acf8344be1185f3db469b7208fb8ab093bbaecdc9f42bf4104d808767e92ebeffff71f951104d1540b8f209ba2835');
PRAGMA user_version = 1;
