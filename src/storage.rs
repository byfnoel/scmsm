use crate::telemetry::{DeviceStatus, EnvironmentReading, MotionReading, Telemetry};
use chrono::Utc;
use sqlx::SqlitePool;
use std::error::Error;

pub async fn store_telemetry(
    pool: &SqlitePool,
    message: Telemetry,
) -> Result<bool, Box<dyn Error + Send + Sync>> {
    let json = serde_json::to_string(&message)?;
    let occurred_at = message.timestamp().to_rfc3339();
    let device_id = message.device_id().to_owned();
    let mode = message.mode().as_str();
    let event_type = message.event_type();

    match &message {
        Telemetry::Status(value) => store_status(pool, value).await?,
        _ => {
            let connected =
                sqlx::query_scalar::<_, bool>("SELECT connected FROM devices WHERE device_id = ?")
                    .bind(&device_id)
                    .fetch_optional(pool)
                    .await?;
            if connected != Some(true) {
                return Ok(false);
            }

            match &message {
                Telemetry::Motion(value) => store_motion(pool, value).await?,
                Telemetry::Environment(value) => store_environment(pool, value).await?,
                Telemetry::Status(_) => unreachable!(),
            }
        }
    }

    sqlx::query(
        "INSERT INTO events (device_id, event_type, mode, payload, occurred_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&device_id)
    .bind(event_type)
    .bind(mode)
    .bind(json)
    .bind(occurred_at)
    .execute(pool)
    .await?;

    Ok(true)
}

async fn store_status(
    pool: &SqlitePool,
    value: &DeviceStatus,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let timestamp = value.timestamp.to_rfc3339();
    let sensors = serde_json::to_string(&value.sensors)?;
    sqlx::query(
        "INSERT INTO devices (device_id, mode, connected, sensors, last_seen, motion_count, last_motion) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(device_id) DO UPDATE SET mode=excluded.mode, connected=excluded.connected, \
         sensors=excluded.sensors, last_seen=excluded.last_seen, motion_count=excluded.motion_count, \
         last_motion=excluded.last_motion",
    )
    .bind(&value.device_id)
    .bind(value.mode.as_str())
    .bind(value.connected)
    .bind(sensors)
    .bind(timestamp)
    .bind(value.motion_count as i64)
    .bind(value.last_motion.map(|time| time.to_rfc3339()))
    .execute(pool)
    .await?;

    let timestamp = Utc::now().to_rfc3339();
    set_alert(
        pool,
        &value.device_id,
        "device_timeout",
        if value.connected {
            None
        } else {
            Some(("warning", "Device disconnected"))
        },
        timestamp.clone(),
    )
    .await?;
    set_alert(
        pool,
        &value.device_id,
        "pir_unavailable",
        if value.connected && !value.sensors.pir {
            Some(("warning", "PIR sensor is unavailable"))
        } else {
            None
        },
        timestamp.clone(),
    )
    .await?;
    set_alert(
        pool,
        &value.device_id,
        "dht11_unavailable",
        if value.connected && !value.sensors.dht11 {
            Some(("warning", "DHT11 sensor is unavailable"))
        } else {
            None
        },
        timestamp,
    )
    .await?;
    Ok(())
}

async fn store_motion(
    pool: &SqlitePool,
    value: &MotionReading,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let timestamp = value.timestamp.to_rfc3339();
    sqlx::query(
        "INSERT INTO motion_events (device_id, detected, event_count, mode, recorded_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&value.device_id)
    .bind(value.detected)
    .bind(value.event_count as i64)
    .bind(value.mode.as_str())
    .bind(&timestamp)
    .execute(pool)
    .await?;

    sqlx::query("UPDATE devices SET motion_count = ?, last_motion = COALESCE(?, last_motion), last_seen = ? WHERE device_id = ?")
        .bind(value.event_count as i64)
        .bind(value.last_motion.map(|time| time.to_rfc3339()))
        .bind(&timestamp)
        .bind(&value.device_id)
        .execute(pool)
        .await?;

    if settings_bool(pool, "unexpected_motion_enabled").await? && value.detected {
        set_alert(
            pool,
            &value.device_id,
            "unexpected_motion",
            Some(("warning", "Unexpected movement detected")),
            timestamp,
        )
        .await?;
    }
    Ok(())
}

async fn store_environment(
    pool: &SqlitePool,
    value: &EnvironmentReading,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let timestamp = value.timestamp.to_rfc3339();
    let values_are_valid = value
        .temperature_c
        .is_some_and(|value| (0.0..=50.0).contains(&value))
        && value
            .humidity_percent
            .is_some_and(|value| (20.0..=90.0).contains(&value));

    if value.sensor_connected && !values_are_valid {
        return Err("DHT11 telemetry is missing or outside its operating range".into());
    }

    sqlx::query(
        "INSERT INTO environment_readings (device_id, temperature, humidity, sensor_connected, mode, recorded_at) \
         SELECT ?, ?, ?, ?, ?, ? WHERE ? = 1",
    )
    .bind(&value.device_id)
    .bind(value.temperature_c.unwrap_or_default())
    .bind(value.humidity_percent.unwrap_or_default())
    .bind(value.sensor_connected)
    .bind(value.mode.as_str())
    .bind(&timestamp)
    .bind(values_are_valid)
    .execute(pool)
    .await?;

    sqlx::query("UPDATE devices SET last_seen = ? WHERE device_id = ?")
        .bind(&timestamp)
        .bind(&value.device_id)
        .execute(pool)
        .await?;

    if !value.sensor_connected {
        set_alert(
            pool,
            &value.device_id,
            "dht11_unavailable",
            Some(("warning", "DHT11 sensor is unavailable")),
            timestamp,
        )
        .await?;
    } else {
        set_alert(
            pool,
            &value.device_id,
            "dht11_unavailable",
            None,
            timestamp.clone(),
        )
        .await?;
        evaluate_environment_alerts(pool, value, timestamp).await?;
    }
    Ok(())
}

async fn evaluate_environment_alerts(
    pool: &SqlitePool,
    value: &EnvironmentReading,
    timestamp: String,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let temp_warning = setting_f64(pool, "temperature_warning_c").await?;
    let temp_critical = setting_f64(pool, "temperature_critical_c").await?;
    let humidity_warning = setting_f64(pool, "humidity_warning_percent").await?;
    let humidity_critical = setting_f64(pool, "humidity_critical_percent").await?;

    let temperature_alert = value.temperature_c.and_then(|reading| {
        if reading >= temp_critical {
            Some((
                "critical",
                format!(
                    "Temperature is {reading:.1} °C (critical threshold {temp_critical:.1} °C)"
                ),
            ))
        } else if reading >= temp_warning {
            Some((
                "warning",
                format!("Temperature is {reading:.1} °C (warning threshold {temp_warning:.1} °C)"),
            ))
        } else {
            None
        }
    });
    set_alert(
        pool,
        &value.device_id,
        "temperature",
        temperature_alert
            .as_ref()
            .map(|(severity, message)| (*severity, message.as_str())),
        timestamp.clone(),
    )
    .await?;

    let humidity_alert = value.humidity_percent.and_then(|reading| {
        if reading >= humidity_critical {
            Some((
                "critical",
                format!(
                    "Humidity is {reading:.1}% RH (critical threshold {humidity_critical:.1}%)"
                ),
            ))
        } else if reading >= humidity_warning {
            Some((
                "warning",
                format!("Humidity is {reading:.1}% RH (warning threshold {humidity_warning:.1}%)"),
            ))
        } else {
            None
        }
    });
    set_alert(
        pool,
        &value.device_id,
        "humidity",
        humidity_alert
            .as_ref()
            .map(|(severity, message)| (*severity, message.as_str())),
        timestamp,
    )
    .await?;
    Ok(())
}

pub async fn set_alert(
    pool: &SqlitePool,
    device_id: &str,
    kind: &str,
    active: Option<(&str, &str)>,
    timestamp: String,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if let Some((severity, message)) = active {
        let updated = sqlx::query(
            "UPDATE alerts SET severity = ?, message = ? WHERE device_id = ? AND kind = ? AND active = 1",
        )
        .bind(severity)
        .bind(message)
        .bind(device_id)
        .bind(kind)
        .execute(pool)
        .await?
        .rows_affected();
        if updated == 0 {
            sqlx::query(
                "INSERT INTO alerts (device_id, kind, severity, message, active, created_at) \
                 VALUES (?, ?, ?, ?, 1, ?)",
            )
            .bind(device_id)
            .bind(kind)
            .bind(severity)
            .bind(message)
            .bind(timestamp)
            .execute(pool)
            .await?;
        }
    } else {
        sqlx::query(
            "UPDATE alerts SET active = 0, resolved_at = ? \
             WHERE device_id = ? AND kind = ? AND active = 1",
        )
        .bind(timestamp)
        .bind(device_id)
        .bind(kind)
        .execute(pool)
        .await?;
    }
    Ok(())
}

async fn settings_bool(pool: &SqlitePool, key: &str) -> Result<bool, Box<dyn Error + Send + Sync>> {
    let value = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(value.is_some_and(|value| value == "true"))
}

async fn setting_f64(pool: &SqlitePool, key: &str) -> Result<f64, Box<dyn Error + Send + Sync>> {
    let value = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_one(pool)
        .await?;
    Ok(value.parse()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::OperatingMode;
    use chrono::Utc;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn environmental_threshold_alerts_resolve_when_readings_normalize() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../data/schema.sql"))
            .execute(&pool)
            .await
            .unwrap();

        store_telemetry(
            &pool,
            Telemetry::Status(DeviceStatus {
                device_id: "pi3-demo".into(),
                connected: true,
                sensors: crate::telemetry::SensorAvailability {
                    pir: true,
                    dht11: true,
                    simulation_running: true,
                },
                motion_count: 0,
                last_motion: None,
                mode: OperatingMode::Simulation,
                timestamp: Utc::now(),
            }),
        )
        .await
        .unwrap();

        store_telemetry(
            &pool,
            Telemetry::Environment(EnvironmentReading {
                device_id: "pi3-demo".into(),
                temperature_c: Some(42.0),
                humidity_percent: Some(80.0),
                sensor_connected: true,
                mode: OperatingMode::Simulation,
                timestamp: Utc::now(),
            }),
        )
        .await
        .unwrap();

        let active = sqlx::query_as::<_, (String, String)>(
            "SELECT kind, severity FROM alerts WHERE active = 1 ORDER BY kind",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            active,
            vec![
                ("humidity".to_owned(), "warning".to_owned()),
                ("temperature".to_owned(), "critical".to_owned())
            ]
        );

        store_telemetry(
            &pool,
            Telemetry::Environment(EnvironmentReading {
                device_id: "pi3-demo".into(),
                temperature_c: Some(22.0),
                humidity_percent: Some(45.0),
                sensor_connected: true,
                mode: OperatingMode::Simulation,
                timestamp: Utc::now(),
            }),
        )
        .await
        .unwrap();
        let active_count =
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM alerts WHERE active = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(active_count, 0);
    }

    #[tokio::test]
    async fn device_shutdown_does_not_report_disconnected_sensors_as_sensor_failures() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../data/schema.sql"))
            .execute(&pool)
            .await
            .unwrap();

        store_telemetry(
            &pool,
            Telemetry::Status(DeviceStatus {
                device_id: "pi3-demo".into(),
                connected: false,
                sensors: crate::telemetry::SensorAvailability {
                    pir: false,
                    dht11: false,
                    simulation_running: false,
                },
                motion_count: 0,
                last_motion: None,
                mode: OperatingMode::Hardware,
                timestamp: Utc::now(),
            }),
        )
        .await
        .unwrap();

        let active = sqlx::query_as::<_, (String, String)>(
            "SELECT kind, severity FROM alerts WHERE active = 1",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            active,
            vec![("device_timeout".to_owned(), "warning".to_owned())]
        );
    }

    #[tokio::test]
    async fn telemetry_from_a_disconnected_device_is_ignored() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../data/schema.sql"))
            .execute(&pool)
            .await
            .unwrap();
        let disconnected_at = Utc::now();

        store_telemetry(
            &pool,
            Telemetry::Status(DeviceStatus {
                device_id: "pi3-demo".into(),
                connected: false,
                sensors: crate::telemetry::SensorAvailability {
                    pir: false,
                    dht11: false,
                    simulation_running: false,
                },
                motion_count: 0,
                last_motion: None,
                mode: OperatingMode::Hardware,
                timestamp: disconnected_at,
            }),
        )
        .await
        .unwrap();

        let accepted = store_telemetry(
            &pool,
            Telemetry::Environment(EnvironmentReading {
                device_id: "pi3-demo".into(),
                temperature_c: Some(23.0),
                humidity_percent: Some(45.0),
                sensor_connected: true,
                mode: OperatingMode::Hardware,
                timestamp: Utc::now(),
            }),
        )
        .await
        .unwrap();

        let event_count = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM events")
            .fetch_one(&pool)
            .await
            .unwrap();
        let reading_count =
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM environment_readings")
                .fetch_one(&pool)
                .await
                .unwrap();
        let connected = sqlx::query_scalar::<_, bool>(
            "SELECT connected FROM devices WHERE device_id = 'pi3-demo'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        assert!(!accepted);
        assert_eq!(event_count, 1);
        assert_eq!(reading_count, 0);
        assert!(!connected);
    }
}
