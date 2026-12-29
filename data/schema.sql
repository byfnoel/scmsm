
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,

    email TEXT NOT NULL UNIQUE COLLATE NOCASE,

    password_hash TEXT NOT NULL,

    role TEXT NOT NULL DEFAULT 'USER'
        CHECK (role IN ('MASTER', 'USER')),

    is_active INTEGER NOT NULL DEFAULT 1
        CHECK (is_active IN (0, 1)),

    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS devices (
    device_id TEXT PRIMARY KEY,
    mode TEXT NOT NULL CHECK (mode IN ('simulation', 'hardware')),
    connected INTEGER NOT NULL DEFAULT 0 CHECK (connected IN (0, 1)),
    sensors TEXT NOT NULL DEFAULT '{}',
    last_seen TEXT NOT NULL,
    motion_count INTEGER NOT NULL DEFAULT 0,
    last_motion TEXT
);

CREATE TABLE IF NOT EXISTS device_controls (
    device_id TEXT PRIMARY KEY,
    mode TEXT NOT NULL CHECK (mode IN ('simulation', 'hardware')),
    simulation_running INTEGER NOT NULL DEFAULT 1 CHECK (simulation_running IN (0, 1)),
    anomaly_rate REAL NOT NULL DEFAULT 0.03 CHECK (anomaly_rate BETWEEN 0 AND 0.25),
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS environment_readings (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL REFERENCES devices(device_id),
    temperature REAL NOT NULL,
    humidity REAL NOT NULL,
    sensor_connected INTEGER NOT NULL CHECK (sensor_connected IN (0, 1)),
    mode TEXT NOT NULL CHECK (mode IN ('simulation', 'hardware')),
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_environment_device_time
    ON environment_readings(device_id, recorded_at DESC);

CREATE TABLE IF NOT EXISTS motion_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL REFERENCES devices(device_id),
    detected INTEGER NOT NULL CHECK (detected IN (0, 1)),
    event_count INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('simulation', 'hardware')),
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_motion_time
    ON motion_events(recorded_at DESC);

CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL,
    event_type TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('simulation', 'hardware')),
    payload TEXT NOT NULL,
    occurred_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_time
    ON events(occurred_at DESC);

CREATE TABLE IF NOT EXISTS alerts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    severity TEXT NOT NULL CHECK (severity IN ('warning', 'critical')),
    message TEXT NOT NULL,
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    created_at TEXT NOT NULL,
    resolved_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_alerts_active
    ON alerts(active, created_at DESC);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

INSERT OR IGNORE INTO settings (key, value) VALUES
    ('temperature_warning_c', '30'),
    ('temperature_critical_c', '40'),
    ('humidity_warning_percent', '70'),
    ('humidity_critical_percent', '85'),
    ('unexpected_motion_enabled', 'false'),
    ('telemetry_timeout_seconds', '90');

INSERT OR IGNORE INTO devices (
    device_id, mode, connected, sensors, last_seen, motion_count
) VALUES (
    'pi3-demo', 'simulation', 0,
    '{"pir":false,"dht11":false}',
    CURRENT_TIMESTAMP, 0
);

INSERT OR IGNORE INTO device_controls (
    device_id, mode, simulation_running, anomaly_rate
) VALUES (
    'pi3-demo', 'simulation', 1, 0.03
);
