use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

use std::{error::Error, str::FromStr, time::Duration};

pub async fn initialize() -> Result<SqlitePool, Box<dyn Error>> {
    let database_url =
        std::env::var("SCMSM_DATABASE_URL").unwrap_or_else(|_| "sqlite://data/scmsm.db".to_owned());
    let options = SqliteConnectOptions::from_str(&database_url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5));

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    let schema = include_str!("schema.sql");

    sqlx::raw_sql(schema).execute(&pool).await?;

    tracing::info!("SCMSM database initialized successfully");

    Ok(pool)
}

use argon2::{Argon2, password_hash::PasswordHasher};
pub async fn initialize_master(pool: &SqlitePool) -> Result<(), Box<dyn Error>> {
    let existing = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE role = 'MASTER'")
        .fetch_one(pool)
        .await?;

    if existing > 0 {
        tracing::info!("Master administrator already initialized");
        return Ok(());
    }

    let email = std::env::var("SCMSM_MASTER_EMAIL")?;
    let password = std::env::var("SCMSM_MASTER_PASSWORD")?;

    if email.trim().is_empty() || password.len() < 12 {
        return Err("Invalid master administrator credentials".into());
    }

    let password_hash = Argon2::default()
        .hash_password(password.as_bytes())?
        .to_string();

    sqlx::query(
        r#"
        INSERT INTO users (email, password_hash, role)
        VALUES (?, ?, 'MASTER')
        "#,
    )
    .bind(email.trim())
    .bind(password_hash)
    .execute(pool)
    .await?;

    tracing::info!("Master administrator created");

    Ok(())
}
