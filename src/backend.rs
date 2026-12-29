use crate::telemetry::Telemetry;
use crate::{database, storage};
use argon2::{
    Argon2,
    password_hash::{PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json, Router,
    extract::{ConnectInfo, Path, Query, State, WebSocketUpgrade, ws::Message},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, SqlitePool};
use std::{collections::HashMap, error::Error, net::SocketAddr, time::Duration};
use tokio::{net::TcpListener, sync::broadcast};
use tower_http::services::{ServeDir, ServeFile};
use tracing::{error, info, warn};

#[derive(Clone)]
struct AppState {
    pool: SqlitePool,
    updates: broadcast::Sender<String>,
}

pub async fn serve() -> Result<(), Box<dyn Error>> {
    let pool = database::initialize().await?;
    database::initialize_master(&pool).await?;

    let (updates, _) = broadcast::channel(256);
    tokio::spawn(timeout_monitor(pool.clone(), updates.clone()));
    let retention_days = match std::env::var("SCMSM_RETENTION_DAYS") {
        Ok(value) => value.parse::<i64>()?,
        Err(std::env::VarError::NotPresent) => 30,
        Err(error) => return Err(Box::new(error)),
    };
    if !(1..=3650).contains(&retention_days) {
        return Err("SCMSM RETENTION DAYS must be between 1 and 3650".into());
    }
    tokio::spawn(retention_cleanup(pool.clone(), retention_days));

    let state = AppState { pool, updates };
    let app = Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        .route("/api/health", get(|| async { StatusCode::NO_CONTENT }))
        .route("/api/overview", get(overview))
        .route("/api/devices", get(devices))
        .route("/api/environment/history", get(environment_history))
        .route("/api/motion", get(motion_history))
        .route("/api/events", get(recent_events))
        .route("/api/alerts", get(alerts))
        .route(
            "/api/alerts/config",
            get(alert_config).post(update_alert_config),
        )
        .route("/api/alerts/{id}/resolve", post(resolve_alert))
        .route("/api/simulation", post(simulation_control))
        .route("/api/device/mode", post(mode_control))
        .route("/api/device/telemetry", post(device_telemetry))
        .route("/api/device/control", get(device_control))
        .route("/api/ws", get(websocket))
        .with_state(state)
        .fallback_service(
            ServeDir::new("web/dist").not_found_service(ServeFile::new("web/dist/index.html")),
        );

    let address: SocketAddr = std::env::var("SCMSM_LISTEN_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8080".into())
        .parse()?;
    let listener = TcpListener::bind(address).await?;
    info!(%address, "SCMSM API and dashboard server listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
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

#[derive(Deserialize)]
struct LoginRequest {
    email: String,
    password: String,
}

#[derive(Serialize)]
struct UserResponse {
    email: String,
    role: String,
}

async fn login(
    State(state): State<AppState>,
    Json(input): Json<LoginRequest>,
) -> Result<Response, StatusCode> {
    let user = sqlx::query_as::<_, (i64, String, String, String)>(
        "SELECT id, email, password_hash, role FROM users WHERE email = ? AND is_active = 1",
    )
    .bind(input.email.trim())
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::UNAUTHORIZED)?;

    let parsed_hash = PasswordHash::new(&user.2).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Argon2::default()
        .verify_password(input.password.as_bytes(), &parsed_hash)
        .map_err(|_| StatusCode::UNAUTHORIZED)?;

    let token = uuid::Uuid::new_v4().to_string();
    let token_hash = hash_token(&token);
    let expires_at = (Utc::now() + ChronoDuration::hours(12)).to_rfc3339();
    sqlx::query("INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(token_hash)
        .bind(user.0)
        .bind(expires_at)
        .execute(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let secure =
        std::env::var("SCMSM_COOKIE_SECURE").is_ok_and(|value| value.eq_ignore_ascii_case("true"));
    let mut cookie =
        format!("scmsm_session={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=43200");
    if secure {
        cookie.push_str("; Secure");
    }

    let mut response = Json(UserResponse {
        email: user.1,
        role: user.3,
    })
    .into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
    );
    Ok(response)
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, StatusCode> {
    if let Some(token) = session_cookie(&headers) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(hash_token(token))
            .execute(&state.pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }

    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("scmsm_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"),
    );
    Ok(response)
}

async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<UserResponse>, StatusCode> {
    let (email, role) = authenticated_user(&headers, &state.pool).await?;
    Ok(Json(UserResponse { email, role }))
}

async fn authenticated_user(
    headers: &HeaderMap,
    pool: &SqlitePool,
) -> Result<(String, String), StatusCode> {
    let token = session_cookie(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    sqlx::query_as::<_, (String, String)>(
        "SELECT users.email, users.role FROM sessions \
         JOIN users ON users.id = sessions.user_id \
         WHERE sessions.token_hash = ? AND sessions.expires_at > ? AND users.is_active = 1",
    )
    .bind(hash_token(token))
    .bind(Utc::now().to_rfc3339())
    .fetch_optional(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::UNAUTHORIZED)
}

async fn require_auth(headers: &HeaderMap, pool: &SqlitePool) -> Result<(), StatusCode> {
    authenticated_user(headers, pool).await.map(|_| ())
}

fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, value)| (name == "scmsm_session").then_some(value))
}

fn hash_token(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Serialize)]
struct Overview {
    active_devices: i64,
    motion_events_today: i64,
    active_alerts: i64,
    latest_environment: Option<EnvironmentPoint>,
}

#[derive(Clone, Debug, Serialize, FromRow)]
struct EnvironmentPoint {
    temperature_c: f64,
    humidity_percent: f64,
    recorded_at: String,
}

async fn overview(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Overview>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let timeout_seconds = read_alert_config(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .telemetry_timeout_seconds;
    let timeout_interval = format!("-{timeout_seconds} seconds");
    let active_devices = sqlx::query_scalar(
        "SELECT COUNT(*) FROM devices WHERE connected = 1 \
         AND datetime(last_seen) >= datetime('now', ?)",
    )
    .bind(timeout_interval)
    .fetch_one(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let motion_events_today = sqlx::query_scalar(
        "SELECT COUNT(*) FROM motion_events WHERE detected = 1 AND date(recorded_at) = date('now')",
    )
    .fetch_one(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let active_alerts = sqlx::query_scalar("SELECT COUNT(*) FROM alerts WHERE active = 1")
        .fetch_one(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let latest_environment = sqlx::query_as::<_, EnvironmentPoint>(
        "SELECT temperature AS temperature_c, humidity AS humidity_percent, recorded_at \
         FROM environment_readings ORDER BY recorded_at DESC LIMIT 1",
    )
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(Overview {
        active_devices,
        motion_events_today,
        active_alerts,
        latest_environment,
    }))
}

#[derive(Serialize, FromRow)]
struct DeviceRecord {
    device_id: String,
    mode: String,
    connected: bool,
    sensors: String,
    last_seen: String,
    motion_count: i64,
    last_motion: Option<String>,
}

async fn devices(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<DeviceRecord>>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let results = sqlx::query_as::<_, DeviceRecord>(
        "SELECT device_id, mode, connected, sensors, last_seen, motion_count, last_motion \
         FROM devices ORDER BY device_id",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(results))
}

#[derive(Deserialize)]
struct HistoryQuery {
    device_id: Option<String>,
    hours: Option<i64>,
}

async fn environment_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<Vec<EnvironmentPoint>>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let hours = query.hours.unwrap_or(24).clamp(1, 168);
    let interval = format!("-{hours} hours");
    let rows = sqlx::query_as::<_, EnvironmentPoint>(
        "SELECT temperature AS temperature_c, humidity AS humidity_percent, recorded_at \
         FROM environment_readings \
         WHERE datetime(recorded_at) >= datetime('now', ?) \
         AND (? IS NULL OR device_id = ?) ORDER BY recorded_at DESC LIMIT 1000",
    )
    .bind(interval)
    .bind(&query.device_id)
    .bind(&query.device_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
struct MotionRecord {
    detected: bool,
    event_count: i64,
    mode: String,
    recorded_at: String,
}

async fn motion_history(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<MotionRecord>>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let rows = sqlx::query_as::<_, MotionRecord>(
        "SELECT detected, event_count, mode, recorded_at FROM motion_events \
         ORDER BY recorded_at DESC LIMIT 100",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
struct EventRecord {
    id: i64,
    device_id: String,
    event_type: String,
    mode: String,
    payload: String,
    occurred_at: String,
}

async fn recent_events(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<EventRecord>>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let rows = sqlx::query_as::<_, EventRecord>(
        "SELECT id, device_id, event_type, mode, payload, occurred_at \
         FROM events WHERE event_type != 'location' ORDER BY occurred_at DESC LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows))
}

#[derive(Serialize, FromRow)]
struct AlertRecord {
    id: i64,
    device_id: String,
    kind: String,
    severity: String,
    message: String,
    active: bool,
    created_at: String,
    resolved_at: Option<String>,
}

#[derive(Deserialize)]
struct AlertsQuery {
    active: Option<bool>,
}

async fn alerts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AlertsQuery>,
) -> Result<Json<Vec<AlertRecord>>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let rows = sqlx::query_as::<_, AlertRecord>(
        "SELECT id, device_id, kind, severity, message, active, created_at, resolved_at \
         FROM alerts WHERE (? IS NULL OR active = ?) ORDER BY active DESC, created_at DESC LIMIT 100",
    )
    .bind(query.active)
    .bind(query.active)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct AlertConfig {
    temperature_warning_c: f64,
    temperature_critical_c: f64,
    humidity_warning_percent: f64,
    humidity_critical_percent: f64,
    unexpected_motion_enabled: bool,
    telemetry_timeout_seconds: u64,
}

async fn alert_config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AlertConfig>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    read_alert_config(&state.pool)
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn read_alert_config(pool: &SqlitePool) -> Result<AlertConfig, Box<dyn Error + Send + Sync>> {
    let values = sqlx::query_as::<_, (String, String)>("SELECT key, value FROM settings")
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect::<HashMap<_, _>>();
    Ok(AlertConfig {
        temperature_warning_c: setting(&values, "temperature_warning_c")?,
        temperature_critical_c: setting(&values, "temperature_critical_c")?,
        humidity_warning_percent: setting(&values, "humidity_warning_percent")?,
        humidity_critical_percent: setting(&values, "humidity_critical_percent")?,
        unexpected_motion_enabled: values
            .get("unexpected_motion_enabled")
            .is_some_and(|value| value == "true"),
        telemetry_timeout_seconds: setting(&values, "telemetry_timeout_seconds")?,
    })
}

fn setting<T: std::str::FromStr>(
    values: &HashMap<String, String>,
    key: &str,
) -> Result<T, Box<dyn Error + Send + Sync>>
where
    T::Err: Error + Send + Sync + 'static,
{
    Ok(values
        .get(key)
        .ok_or_else(|| format!("Missing setting: {key}"))?
        .parse()?)
}

async fn update_alert_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(config): Json<AlertConfig>,
) -> Result<Json<AlertConfig>, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    if !(0.0..=50.0).contains(&config.temperature_warning_c)
        || !(0.0..=50.0).contains(&config.temperature_critical_c)
        || config.temperature_warning_c >= config.temperature_critical_c
        || !(20.0..=90.0).contains(&config.humidity_warning_percent)
        || !(20.0..=90.0).contains(&config.humidity_critical_percent)
        || config.humidity_warning_percent >= config.humidity_critical_percent
        || !(15..=3600).contains(&config.telemetry_timeout_seconds)
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    for (key, value) in [
        (
            "temperature_warning_c",
            config.temperature_warning_c.to_string(),
        ),
        (
            "temperature_critical_c",
            config.temperature_critical_c.to_string(),
        ),
        (
            "humidity_warning_percent",
            config.humidity_warning_percent.to_string(),
        ),
        (
            "humidity_critical_percent",
            config.humidity_critical_percent.to_string(),
        ),
        (
            "unexpected_motion_enabled",
            config.unexpected_motion_enabled.to_string(),
        ),
        (
            "telemetry_timeout_seconds",
            config.telemetry_timeout_seconds.to_string(),
        ),
    ] {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, ?) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(key)
        .bind(value)
        .bind(Utc::now().to_rfc3339())
        .execute(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    Ok(Json(config))
}

async fn resolve_alert(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<StatusCode, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    sqlx::query("UPDATE alerts SET active = 0, resolved_at = ? WHERE id = ? AND active = 1")
        .bind(Utc::now().to_rfc3339())
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct SimulationRequest {
    device_id: String,
    running: bool,
    anomaly_rate: Option<f64>,
}

async fn simulation_control(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<SimulationRequest>,
) -> Result<StatusCode, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let anomaly_rate = request.anomaly_rate.unwrap_or(0.03);
    if !(0.0..=0.25).contains(&anomaly_rate) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    validate_device_id(&request.device_id)?;
    sqlx::query(
        "INSERT INTO device_controls (device_id, mode, simulation_running, anomaly_rate) \
         VALUES (?, COALESCE((SELECT mode FROM devices WHERE device_id = ?), 'simulation'), ?, ?) \
         ON CONFLICT(device_id) DO UPDATE SET simulation_running = excluded.simulation_running, \
         anomaly_rate = excluded.anomaly_rate, updated_at = CURRENT_TIMESTAMP",
    )
    .bind(&request.device_id)
    .bind(&request.device_id)
    .bind(request.running)
    .bind(anomaly_rate)
    .execute(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let _ = state.updates.send(r#"{"type":"refresh"}"#.to_owned());
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct ModeRequest {
    device_id: String,
    mode: crate::telemetry::OperatingMode,
}

async fn mode_control(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<ModeRequest>,
) -> Result<StatusCode, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    validate_device_id(&request.device_id)?;
    sqlx::query(
        "INSERT OR IGNORE INTO device_controls (device_id, mode, simulation_running, anomaly_rate) \
         VALUES (?, ?, 1, 0.03)",
    )
    .bind(&request.device_id)
    .bind(request.mode.as_str())
    .execute(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    sqlx::query(
        "UPDATE device_controls SET mode = ?, updated_at = CURRENT_TIMESTAMP WHERE device_id = ?",
    )
    .bind(request.mode.as_str())
    .bind(&request.device_id)
    .execute(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let _ = state.updates.send(r#"{"type":"refresh"}"#.to_owned());
    Ok(StatusCode::ACCEPTED)
}

fn validate_device_id(device_id: &str) -> Result<(), StatusCode> {
    if device_id.is_empty()
        || device_id.len() > 64
        || device_id
            .chars()
            .any(|value| !(value.is_ascii_alphanumeric() || matches!(value, '-' | '_')))
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    Ok(())
}

#[derive(Deserialize)]
struct DeviceControlQuery {
    device_id: String,
}

#[derive(Serialize, FromRow)]
struct DeviceControlRecord {
    mode: String,
    simulation_running: bool,
    anomaly_rate: f64,
}

async fn device_control(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Query(query): Query<DeviceControlQuery>,
) -> Result<Json<DeviceControlRecord>, StatusCode> {
    if !peer.ip().is_loopback() {
        return Err(StatusCode::FORBIDDEN);
    }
    validate_device_id(&query.device_id)?;
    sqlx::query(
        "INSERT OR IGNORE INTO device_controls (device_id, mode, simulation_running, anomaly_rate) \
         VALUES (?, COALESCE((SELECT mode FROM devices WHERE device_id = ?), 'simulation'), 1, 0.03)",
    )
    .bind(&query.device_id)
    .bind(&query.device_id)
    .execute(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let control = sqlx::query_as::<_, DeviceControlRecord>(
        "SELECT mode, simulation_running, anomaly_rate FROM device_controls WHERE device_id = ?",
    )
    .bind(query.device_id)
    .fetch_one(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(control))
}

async fn device_telemetry(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(message): Json<Telemetry>,
) -> Result<StatusCode, StatusCode> {
    if !peer.ip().is_loopback() {
        return Err(StatusCode::FORBIDDEN);
    }
    validate_device_id(message.device_id())?;
    let accepted = storage::store_telemetry(&state.pool, message)
        .await
        .map_err(|error| {
            error!(%error, "Unable to store device telemetry");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if accepted {
        let _ = state.updates.send(r#"{"type":"refresh"}"#.to_owned());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn websocket(
    State(state): State<AppState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    require_auth(&headers, &state.pool).await?;
    let updates = state.updates.subscribe();
    Ok(ws
        .on_upgrade(move |socket| websocket_session(socket, updates))
        .into_response())
}

async fn websocket_session(
    socket: axum::extract::ws::WebSocket,
    mut updates: broadcast::Receiver<String>,
) {
    let (mut sender, mut receiver) = socket.split();
    loop {
        tokio::select! {
            update = updates.recv() => {
                match update {
                    Ok(payload) => {
                        if sender.send(Message::Text(payload.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let _ = sender.send(Message::Text(r#"{"type":"refresh"}"#.into())).await;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            frame = receiver.next() => {
                match frame {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Ping(payload))) => {
                        if sender.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

async fn timeout_monitor(pool: SqlitePool, updates: broadcast::Sender<String>) {
    let mut interval = tokio::time::interval(Duration::from_secs(15));
    loop {
        interval.tick().await;
        if let Err(error) = evaluate_timeouts(&pool, &updates).await {
            error!(%error, "Unable to evaluate telemetry timeouts");
        }
    }
}

async fn retention_cleanup(pool: SqlitePool, retention_days: i64) {
    let interval_modifier = format!("-{retention_days} days");
    let mut interval = tokio::time::interval(Duration::from_secs(24 * 60 * 60));
    loop {
        interval.tick().await;
        for (table, time_column) in [
            ("environment_readings", "recorded_at"),
            ("motion_events", "recorded_at"),
            ("events", "occurred_at"),
        ] {
            let query =
                format!("DELETE FROM {table} WHERE datetime({time_column}) < datetime('now', ?)");
            if let Err(error) = sqlx::query(&query)
                .bind(&interval_modifier)
                .execute(&pool)
                .await
            {
                error!(%error, %table, "Telemetry retention cleanup failed");
            }
        }
        if let Err(error) = sqlx::query(
            "DELETE FROM alerts WHERE active = 0 AND datetime(resolved_at) < datetime('now', '-90 days')",
        )
        .execute(&pool)
        .await
        {
            error!(%error, "Resolved alert retention cleanup failed");
        }
        if let Err(error) = sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
            .bind(Utc::now().to_rfc3339())
            .execute(&pool)
            .await
        {
            error!(%error, "Expired session cleanup failed");
        }
    }
}

#[derive(FromRow)]
struct SeenDevice {
    device_id: String,
    last_seen: String,
}

async fn evaluate_timeouts(
    pool: &SqlitePool,
    updates: &broadcast::Sender<String>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let config = read_alert_config(pool).await?;
    let devices = sqlx::query_as::<_, SeenDevice>(
        "SELECT device_id, last_seen FROM devices WHERE connected = 1",
    )
    .fetch_all(pool)
    .await?;
    let now = Utc::now();
    for device in devices {
        let last_seen = DateTime::parse_from_rfc3339(&device.last_seen)?.with_timezone(&Utc);
        let elapsed = now.signed_duration_since(last_seen).num_seconds().max(0) as u64;
        if elapsed > config.telemetry_timeout_seconds {
            sqlx::query("UPDATE devices SET connected = 0 WHERE device_id = ?")
                .bind(&device.device_id)
                .execute(pool)
                .await?;
            let severity = if elapsed > config.telemetry_timeout_seconds.saturating_mul(3) {
                "critical"
            } else {
                "warning"
            };
            storage::set_alert(
                pool,
                &device.device_id,
                "device_timeout",
                Some((severity, "Device telemetry has stopped")),
                now.to_rfc3339(),
            )
            .await?;
            let _ = updates.send(r#"{"type":"refresh"}"#.to_owned());
        }
    }
    Ok(())
}
