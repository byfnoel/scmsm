use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatingMode {
    Simulation,
    Hardware,
}

impl OperatingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simulation => "simulation",
            Self::Hardware => "hardware",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Telemetry {
    Motion(MotionReading),
    Environment(EnvironmentReading),
    Status(DeviceStatus),
}

impl Telemetry {
    pub fn device_id(&self) -> &str {
        match self {
            Self::Motion(value) => &value.device_id,
            Self::Environment(value) => &value.device_id,
            Self::Status(value) => &value.device_id,
        }
    }

    pub fn mode(&self) -> OperatingMode {
        match self {
            Self::Motion(value) => value.mode,
            Self::Environment(value) => value.mode,
            Self::Status(value) => value.mode,
        }
    }

    pub fn timestamp(&self) -> DateTime<Utc> {
        match self {
            Self::Motion(value) => value.timestamp,
            Self::Environment(value) => value.timestamp,
            Self::Status(value) => value.timestamp,
        }
    }

    pub fn event_type(&self) -> &'static str {
        match self {
            Self::Motion(_) => "motion",
            Self::Environment(_) => "environment",
            Self::Status(_) => "status",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MotionReading {
    pub device_id: String,
    pub detected: bool,
    pub event_count: u64,
    pub last_motion: Option<DateTime<Utc>>,
    pub mode: OperatingMode,
    pub timestamp: DateTime<Utc>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EnvironmentReading {
    pub device_id: String,
    pub temperature_c: Option<f64>,
    pub humidity_percent: Option<f64>,
    pub sensor_connected: bool,
    pub mode: OperatingMode,
    pub timestamp: DateTime<Utc>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SensorAvailability {
    pub pir: bool,
    pub dht11: bool,
    pub simulation_running: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DeviceStatus {
    pub device_id: String,
    pub connected: bool,
    pub sensors: SensorAvailability,
    pub motion_count: u64,
    pub last_motion: Option<DateTime<Utc>>,
    pub mode: OperatingMode,
    pub timestamp: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_is_tagged_for_json_storage() {
        let value = Telemetry::Environment(EnvironmentReading {
            device_id: "pi-test".into(),
            temperature_c: Some(23.5),
            humidity_percent: Some(48.0),
            sensor_connected: true,
            mode: OperatingMode::Simulation,
            timestamp: Utc::now(),
        });

        let json = serde_json::to_value(value).unwrap();
        assert_eq!(json["type"], "environment");
        assert_eq!(json["mode"], "simulation");
        assert_eq!(json["temperature_c"], 23.5);
    }
}
