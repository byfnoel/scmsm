use std::error::Error;
use tracing::{Level, event};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    tracing_subscriber::fmt::init();
    event!(Level::INFO, "Starting SCMSM API...");
    scmsm::backend::serve().await
}
