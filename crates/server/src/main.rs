mod app;
mod config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let config = config::Config::from_env();
    tracing::info!(
        bind = %config.bind,
        session_ttl_days = config.session_ttl_days,
        rate_limit_max = config.rate_limit_max,
        database = if config.database_url.is_some() { "configured" } else { "absent" },
    );

    // Lazy so the server boots (and serves /healthz) even when MySQL is down;
    // migrations run here once Task 4 lands.
    let pool = match &config.database_url {
        Some(url) => Some(
            sqlx::mysql::MySqlPoolOptions::new()
                .max_connections(10)
                .connect_lazy(url)?,
        ),
        None => None,
    };

    if let Some(pool) = &pool {
        sqlx::migrate!("./migrations").run(pool).await?;
        tracing::info!("database migrations applied");
    }

    let listener = tokio::net::TcpListener::bind(&config.bind).await?;
    axum::serve(listener, app::build_router(app::AppState { config, pool })).await?;
    Ok(())
}
