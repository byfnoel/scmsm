use chrono::Utc;
use scmsm::telemetry::{
    DeviceStatus, EnvironmentReading, MotionReading, OperatingMode, SensorAvailability, Telemetry,
};
use serde::Deserialize;
use std::{error::Error, time::Duration};
use tokio::time::Instant;
use tracing::{Level, error, event, info, warn};

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone)]
struct Config {
    device_id: String,
    api_url: String,
    motion_min_seconds: u64,
    motion_max_seconds: u64,
    pir_gpio: u8,
    dht11_gpio: u8,
}

impl Config {
    fn from_env() -> Result<Self, Box<dyn Error>> {
        let motion_min_seconds = env_parse("SCMSM_SIM_MOTION_MIN_SECONDS", 30u64)?;
        let motion_max_seconds = env_parse("SCMSM_SIM_MOTION_MAX_SECONDS", 90u64)?;
        if motion_min_seconds == 0 || motion_min_seconds > motion_max_seconds {
            return Err("Invalid test motion interval configuration".into());
        }
        let device_id = std::env::var("SCMSM_DEVICE_ID").unwrap_or_else(|_| "pi3-demo".into());
        let api_url = std::env::var("SCMSM_API_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8080".into())
            .trim_end_matches('/')
            .to_owned();
        if device_id.is_empty()
            || device_id.contains('/')
            || device_id.contains('+')
            || device_id.contains('#')
        {
            return Err("Device ID must be nonempty".into());
        }
        Ok(Self {
            device_id,
            api_url,
            motion_min_seconds,
            motion_max_seconds,
            pir_gpio: env_parse("SCMSM_PIR_GPIO", 17u8)?,
            dht11_gpio: env_parse("SCMSM_DHT11_GPIO", 4u8)?,
        })
    }
}

fn env_parse<T>(name: &str, default: T) -> Result<T, Box<dyn Error>>
where
    T: std::str::FromStr,
    T::Err: Error + 'static,
{
    match std::env::var(name) {
        Ok(value) => Ok(value.parse()?),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(Box::new(error)),
    }
}

async fn load_control(
    client: &reqwest::Client,
    api_url: &str,
    device_id: &str,
) -> Result<DeviceControl, reqwest::Error> {
    let control = client
        .get(format!("{api_url}/api/device/control"))
        .query(&[("device_id", device_id)])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(control)
}

fn parse_mode(value: &str) -> Result<OperatingMode, std::io::Error> {
    match value {
        "simulation" => Ok(OperatingMode::Simulation),
        "hardware" => Ok(OperatingMode::Hardware),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "device mode must be simulation or hardware",
        )),
    }
}

#[derive(Deserialize)]
struct DeviceControl {
    mode: String,
    simulation_running: bool,
    anomaly_rate: f64,
}

struct DeviceSnapshot {
    mode: OperatingMode,
    simulation_running: bool,
    pir_available: bool,
    dht11_available: bool,
    motion_count: u64,
    last_motion: Option<chrono::DateTime<Utc>>,
    connected: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();
    let config = Config::from_env()?;
    let client = reqwest::Client::new();
    let control = load_control(&client, &config.api_url, &config.device_id).await?;
    let mut mode = parse_mode(&control.mode)?;
    let mut anomaly_rate = control.anomaly_rate;
    let mut simulation_running = control.simulation_running;
    let mut motion_count = 0u64;
    let mut last_motion = None;
    let mut motion_detected = false;
    let mut pir_available = mode == OperatingMode::Simulation;
    let mut dht11_available = mode == OperatingMode::Simulation;
    let mut motion_clear_at = Instant::now();
    let mut next_motion_at = Instant::now() + Duration::from_secs(5);

    #[cfg(target_os = "linux")]
    let mut hardware = match HardwareSensors::new(config.pir_gpio, config.dht11_gpio) {
        Ok(sensors) => Some(sensors),
        Err(error) => {
            warn!(%error, "Hardware sensors could not be initialized");
            None
        }
    };

    #[cfg(not(target_os = "linux"))]
    let mut hardware: Option<HardwareSensors> = None;

    if mode == OperatingMode::Hardware && hardware.is_none() {
        warn!(
            "Hardware mode requested but no GPIO interface is available; no synthetic readings will be generated"
        );
    }

    info!(
        device_id = %config.device_id,
        mode = mode.as_str(),
        "SCMSM device service started"
    );
    publish_status(
        &client,
        &config,
        DeviceSnapshot {
            mode,
            simulation_running,
            pir_available,
            dht11_available,
            motion_count,
            last_motion,
            connected: true,
        },
    )
    .await;

    let mut motion_tick = tokio::time::interval(Duration::from_millis(100));
    let mut environment_tick = tokio::time::interval(Duration::from_secs(7));
    let mut status_tick = tokio::time::interval(Duration::from_secs(30));
    let mut control_tick = tokio::time::interval(Duration::from_secs(1));
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            _ = &mut shutdown => {
                info!("Shutdown signal received");
                break;
            }
            _ = control_tick.tick() => {
                match load_control(&client, &config.api_url, &config.device_id).await {
                    Ok(control) => match parse_mode(&control.mode) {
                        Ok(requested_mode) => {
                            let changed = mode != requested_mode
                                || simulation_running != control.simulation_running
                                || (anomaly_rate - control.anomaly_rate).abs() > f64::EPSILON;
                            mode = requested_mode;
                            simulation_running = control.simulation_running;
                            anomaly_rate = control.anomaly_rate;
                            if changed {
                                info!(mode = mode.as_str(), simulation_running, "Device settings updated");
                                publish_status(
                                    &client,
                                    &config,
                                    DeviceSnapshot {
                                        mode,
                                        simulation_running,
                                        pir_available,
                                        dht11_available,
                                        motion_count,
                                        last_motion,
                                        connected: true,
                                    },
                                ).await;
                            }
                        }
                        Err(error) => warn!(%error, "Ignoring invalid device mode in SQLite"),
                    },
                    Err(error) => warn!(%error, "Unable to read device settings from SQLite"),
                }
            }
            _ = motion_tick.tick() => {
                if mode == OperatingMode::Simulation && simulation_running {
                    if !motion_detected && Instant::now() >= next_motion_at {
                        motion_detected = true;
                        motion_count += 1;
                        last_motion = Some(Utc::now());
                        motion_clear_at = Instant::now() + Duration::from_secs(rand::random_range(1..=4));
                        next_motion_at = Instant::now() + Duration::from_secs(
                            rand::random_range(config.motion_min_seconds..=config.motion_max_seconds),
                        );
                        publish_motion(&client, &config, mode, true, motion_count, last_motion).await;
                    } else if motion_detected && Instant::now() >= motion_clear_at {
                        motion_detected = false;
                        publish_motion(&client, &config, mode, false, motion_count, last_motion).await;
                    }
                } else if mode == OperatingMode::Hardware {
                    if let Some(sensors) = hardware.as_mut() {
                        let current = sensors.motion_detected();
                        match current {
                            Ok(current) if current != motion_detected => {
                                pir_available = true;
                                motion_detected = current;
                                if current {
                                    motion_count += 1;
                                    last_motion = Some(Utc::now());
                                    event!(Level::WARN, "PIR motion detected");
                                }
                                publish_motion(&client, &config, mode, current, motion_count, last_motion).await;
                            }
                            Err(error) => {
                                pir_available = false;
                                warn!(%error, "Unable to read PIR sensor");
                            }
                            Ok(_) => pir_available = true,
                        }
                    } else {
                        pir_available = false;
                    }
                }
            }
            _ = environment_tick.tick() => {
                if mode == OperatingMode::Simulation {
                    if simulation_running {
                        let (temperature, humidity) = simulated_environment(anomaly_rate);
                        publish(
                            &client,
                            &config.api_url,
                            Telemetry::Environment(EnvironmentReading {
                                device_id: config.device_id.clone(),
                                temperature_c: Some(temperature),
                                humidity_percent: Some(humidity),
                                sensor_connected: true,
                                mode,
                                timestamp: Utc::now(),
                            }),
                        ).await;
                    }
                } else {
                    let reading = match hardware.as_mut() {
                        Some(sensors) => match sensors.read_dht11() {
                            Ok(reading) => Some(reading),
                            Err(error) => {
                                warn!(%error, "DHT11 reading failed");
                                None
                            }
                        },
                        None => None,
                    };
                    let sensor_connected = reading.is_some();
                    dht11_available = sensor_connected;
                    if !sensor_connected {
                        warn!("DHT11 reading unavailable; publishing sensor status without synthetic values");
                    }
                    publish(
                        &client,
                        &config.api_url,
                        Telemetry::Environment(EnvironmentReading {
                            device_id: config.device_id.clone(),
                            temperature_c: reading.map(|value| value.0),
                            humidity_percent: reading.map(|value| value.1),
                            sensor_connected,
                            mode,
                            timestamp: Utc::now(),
                        }),
                    ).await;
                }
            }
            _ = status_tick.tick() => {
                publish_status(
                    &client,
                    &config,
                    DeviceSnapshot {
                        mode,
                        simulation_running,
                        pir_available,
                        dht11_available,
                        motion_count,
                        last_motion,
                        connected: true,
                    },
                ).await;
            }
        }
    }

    publish_status(
        &client,
        &config,
        DeviceSnapshot {
            mode,
            simulation_running,
            pir_available: false,
            dht11_available: false,
            motion_count,
            last_motion,
            connected: false,
        },
    )
    .await;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    result = tokio::signal::ctrl_c() => {
                        if let Err(error) = result {
                            warn!(%error, "Unable to listen for Ctrl-C");
                        }
                    }
                    _ = terminate.recv() => {}
                }
            }
            Err(error) => {
                warn!(%error, "Unable to listen for SIGTERM");
                if let Err(error) = tokio::signal::ctrl_c().await {
                    warn!(%error, "Unable to listen for Ctrl-C");
                }
            }
        }
    }

    #[cfg(not(unix))]
    if let Err(error) = tokio::signal::ctrl_c().await {
        warn!(%error, "Unable to listen for Ctrl-C");
    }
}

async fn publish_status(client: &reqwest::Client, config: &Config, status: DeviceSnapshot) {
    let simulated = status.mode == OperatingMode::Simulation;
    publish(
        client,
        &config.api_url,
        Telemetry::Status(DeviceStatus {
            device_id: config.device_id.clone(),
            connected: status.connected,
            sensors: SensorAvailability {
                pir: status.connected && (simulated || status.pir_available),
                dht11: status.connected && (simulated || status.dht11_available),
                simulation_running: simulated && status.simulation_running,
            },
            motion_count: status.motion_count,
            last_motion: status.last_motion,
            mode: status.mode,
            timestamp: Utc::now(),
        }),
    )
    .await;
}

async fn publish_motion(
    client: &reqwest::Client,
    config: &Config,
    mode: OperatingMode,
    detected: bool,
    event_count: u64,
    last_motion: Option<chrono::DateTime<Utc>>,
) {
    let message = Telemetry::Motion(MotionReading {
        device_id: config.device_id.clone(),
        detected,
        event_count,
        last_motion,
        mode,
        timestamp: Utc::now(),
    });
    publish(client, &config.api_url, message).await;
}

async fn publish(client: &reqwest::Client, api_url: &str, telemetry: Telemetry) {
    if let Err(error) = client
        .post(format!("{api_url}/api/device/telemetry"))
        .json(&telemetry)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
    {
        error!(%error, "Unable to send device telemetry to the SCMSM API");
    }
}

fn simulated_environment(anomaly_rate: f64) -> (f64, f64) {
    let day_phase = Utc::now().timestamp() as f64 / 86_400.0 * std::f64::consts::TAU;
    let mut temperature = 22.0 + 2.5 * day_phase.sin() + rand::random_range(-0.4..=0.4);
    let mut humidity = 48.0 + 9.0 * (day_phase + 0.7).cos() + rand::random_range(-1.5..=1.5);
    if rand::random::<f64>() < anomaly_rate {
        if rand::random::<bool>() {
            temperature = rand::random_range(31.0..=42.0);
        } else {
            humidity = rand::random_range(72.0..=88.0);
        }
    }
    (temperature.clamp(0.0, 50.0), humidity.clamp(20.0, 90.0))
}

#[cfg(target_os = "linux")]
struct HardwareSensors {
    gpio: rppal::gpio::Gpio,
    pir: rppal::gpio::InputPin,
    dht11_gpio: u8,
}

#[cfg(target_os = "linux")]
impl HardwareSensors {
    fn new(pir_gpio: u8, dht11_gpio: u8) -> Result<Self, Box<dyn Error>> {
        let gpio = rppal::gpio::Gpio::new()?;
        let pir = gpio.get(pir_gpio)?.into_input();
        Ok(Self {
            gpio,
            pir,
            dht11_gpio,
        })
    }

    fn motion_detected(&self) -> Result<bool, Box<dyn Error>> {
        Ok(self.pir.is_high())
    }

    fn read_dht11(&mut self) -> Result<(f64, f64), Box<dyn Error>> {
        use rppal::gpio::{Bias, IoPin, Level, Mode};
        use std::time::Instant as StdInstant;

        fn wait_level(pin: &IoPin, target: Level, timeout: Duration) -> Result<(), Box<dyn Error>> {
            let started = StdInstant::now();
            while started.elapsed() < timeout {
                if pin.read() == target {
                    return Ok(());
                }
                std::hint::spin_loop();
            }
            Err("DHT11 signal timed out".into())
        }

        let mut pin = self.gpio.get(self.dht11_gpio)?.into_io(Mode::Output);
        pin.set_low();
        std::thread::sleep(Duration::from_millis(18));
        pin.set_high();
        std::thread::sleep(Duration::from_micros(30));
        pin.set_mode(Mode::Input);
        pin.set_bias(Bias::PullUp);

        wait_level(&pin, Level::Low, Duration::from_micros(120))?;
        wait_level(&pin, Level::High, Duration::from_micros(120))?;
        wait_level(&pin, Level::Low, Duration::from_micros(120))?;

        let mut bytes = [0u8; 5];
        for byte in &mut bytes {
            for bit in (0..8).rev() {
                wait_level(&pin, Level::High, Duration::from_micros(100))?;
                let high_started = StdInstant::now();
                wait_level(&pin, Level::Low, Duration::from_micros(120))?;
                if high_started.elapsed() > Duration::from_micros(50) {
                    *byte |= 1 << bit;
                }
            }
        }

        if bytes[..4]
            .iter()
            .fold(0u8, |sum, value| sum.wrapping_add(*value))
            != bytes[4]
        {
            return Err("DHT11 checksum mismatch".into());
        }

        let humidity = f64::from(bytes[0]) + f64::from(bytes[1]) / 10.0;
        let temperature = f64::from(bytes[2] & 0x7f) + f64::from(bytes[3]) / 10.0;
        if !(0.0..=50.0).contains(&temperature) || !(20.0..=90.0).contains(&humidity) {
            return Err("DHT11 reading outside its rated operating range".into());
        }
        Ok((temperature, humidity))
    }
}

#[cfg(not(target_os = "linux"))]
struct HardwareSensors;

#[cfg(not(target_os = "linux"))]
impl HardwareSensors {
    fn motion_detected(&self) -> Result<bool, Box<dyn Error>> {
        Err(std::io::Error::other("GPIO hardware access is only available on Linux").into())
    }

    fn read_dht11(&mut self) -> Result<(f64, f64), Box<dyn Error>> {
        Err(std::io::Error::other("GPIO hardware access is only available on Linux").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_dht11_values_stay_within_sensor_range() {
        for _ in 0..1_000 {
            let (temperature, humidity) = simulated_environment(0.25);
            assert!((0.0..=50.0).contains(&temperature));
            assert!((20.0..=90.0).contains(&humidity));
        }
    }
}
