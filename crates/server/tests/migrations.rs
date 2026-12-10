//! Gated integration test: applies migrations to a real MySQL.
//! Skips cleanly when VOID_TEST_DATABASE_URL is unset.

async fn test_pool() -> Option<sqlx::MySqlPool> {
    match std::env::var("VOID_TEST_DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => Some(
            sqlx::mysql::MySqlPoolOptions::new()
                .max_connections(3)
                .connect(&url)
                .await
                .expect("connect to test database"),
        ),
        _ => {
            eprintln!("SKIP: VOID_TEST_DATABASE_URL unset");
            None
        }
    }
}

#[tokio::test]
async fn migrations_apply_cleanly() {
    let Some(pool) = test_pool().await else {
        return;
    };
    // Applying twice must be idempotent (sqlx tracks applied versions).
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    // MySQL 8 reports information_schema strings as VARBINARY on the wire;
    // CONVERT makes them decode cleanly into String.
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT CONVERT(table_name USING utf8mb4) FROM information_schema.tables \
         WHERE table_schema = DATABASE()",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let names: Vec<String> = rows.into_iter().map(|(n,)| n).collect();
    for expected in [
        "users",
        "sessions",
        "guilds",
        "guild_memberships",
        "channels",
        "messages",
        "read_states",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "missing table {expected}, have {names:?}"
        );
    }
}
