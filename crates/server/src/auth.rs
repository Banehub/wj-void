use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use sha2::{Digest, Sha256};
use shared::UserPublic;
use sqlx::MySqlPool;

#[derive(Debug)]
pub enum AuthError {
    InvalidUsername(&'static str),
    InvalidPassword(&'static str),
    UsernameTaken,
    BadCredentials,
    Internal(String),
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            AuthError::InvalidUsername(m) => (StatusCode::BAD_REQUEST, (*m).to_string()),
            AuthError::InvalidPassword(m) => (StatusCode::BAD_REQUEST, (*m).to_string()),
            AuthError::UsernameTaken => (StatusCode::CONFLICT, "username is already taken".into()),
            AuthError::BadCredentials => {
                (StatusCode::UNAUTHORIZED, "invalid username or password".into())
            }
            AuthError::Internal(m) => {
                tracing::error!("internal auth error: {m}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal error".to_string(),
                )
            }
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

pub fn hash_password(password: &str) -> String {
    let salt = SaltString::generate(&mut argon2::password_hash::rand_core::OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .expect("argon2 hashing cannot fail with a generated salt")
        .to_string()
}

pub fn verify_password(hash: &str, password: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// Returns `(token, token_hash)` — the client keeps `token`, the database
/// stores only `token_hash` (SHA-256, hex).
pub fn new_session_token() -> (String, String) {
    let mut buf = [0u8; 32];
    getrandom::getrandom(&mut buf).expect("system randomness available");
    let token: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    let digest = Sha256::digest(token.as_bytes());
    let token_hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    (token, token_hash)
}

pub fn validate_username(input: &str) -> Result<String, AuthError> {
    let username = input.trim().to_ascii_lowercase();
    if username.len() < 2 || username.len() > 32 {
        return Err(AuthError::InvalidUsername(
            "username must be 2-32 characters",
        ));
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        return Err(AuthError::InvalidUsername(
            "username may contain only a-z, 0-9, underscore, and dot",
        ));
    }
    Ok(username)
}

pub fn check_password(password: &str) -> Result<(), AuthError> {
    if password.len() < 8 {
        return Err(AuthError::InvalidPassword(
            "password must be at least 8 characters",
        ));
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: i64,
    username: String,
    avatar_url: Option<String>,
}

impl From<UserRow> for UserPublic {
    fn from(row: UserRow) -> Self {
        UserPublic {
            id: row.id,
            username: row.username,
            avatar_url: row.avatar_url,
        }
    }
}

fn map_sqlx(err: sqlx::Error) -> AuthError {
    match &err {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("1062") => {
            AuthError::UsernameTaken
        }
        other => AuthError::Internal(other.to_string()),
    }
}

pub async fn create_user(
    pool: &MySqlPool,
    username: &str,
    password: &str,
) -> Result<UserPublic, AuthError> {
    let username = validate_username(username)?;
    check_password(password)?;
    let hash = hash_password(password);
    sqlx::query("INSERT INTO users (username, password_hash) VALUES (?, ?)")
        .bind(&username)
        .bind(&hash)
        .execute(pool)
        .await
        .map_err(map_sqlx)?;
    let row: UserRow = sqlx::query_as(
        "SELECT id, username, avatar_url FROM users WHERE username = ?",
    )
    .bind(&username)
    .fetch_one(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.into())
}

pub async fn login(
    pool: &MySqlPool,
    username: &str,
    password: &str,
    ttl_days: u32,
) -> Result<(String, UserPublic), AuthError> {
    let username = username.trim().to_ascii_lowercase();
    #[derive(sqlx::FromRow)]
    struct LoginRow {
        id: i64,
        username: String,
        avatar_url: Option<String>,
        password_hash: String,
    }
    let row: Option<LoginRow> = sqlx::query_as(
        "SELECT id, username, avatar_url, password_hash FROM users WHERE username = ?",
    )
    .bind(&username)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    let row = match row {
        Some(row) if verify_password(&row.password_hash, password) => row,
        // Same error for unknown user and wrong password: no user enumeration.
        _ => return Err(AuthError::BadCredentials),
    };
    let (token, token_hash) = new_session_token();
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at) \
         VALUES (?, ?, DATE_ADD(NOW(), INTERVAL ? DAY))",
    )
    .bind(&token_hash)
    .bind(row.id)
    .bind(ttl_days as i64)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok((
        token,
        UserPublic {
            id: row.id,
            username: row.username,
            avatar_url: row.avatar_url,
        },
    ))
}

pub async fn logout(pool: &MySqlPool, token: &str) -> Result<(), AuthError> {
    let digest = Sha256::digest(token.as_bytes());
    let token_hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
        .bind(&token_hash)
        .execute(pool)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// Returns the user behind a valid, unexpired session token, if any.
pub async fn resolve_session(pool: &MySqlPool, token: &str) -> Option<UserPublic> {
    let digest = Sha256::digest(token.as_bytes());
    let token_hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let row: Option<UserRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.avatar_url \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         WHERE s.token_hash = ? AND s.expires_at > NOW()",
    )
    .bind(&token_hash)
    .fetch_optional(pool)
    .await
    .ok()?;
    row.map(UserPublic::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2id_hashes_and_verifies() {
        let hash = hash_password("hunter2hunter2");
        assert!(hash.starts_with("$argon2id$"), "got {hash}");
        assert!(verify_password(&hash, "hunter2hunter2"));
        assert!(!verify_password(&hash, "wrong-password"));
        assert!(!verify_password("garbage", "hunter2hunter2"));
    }

    #[test]
    fn salts_are_random_per_hash() {
        assert_ne!(hash_password("same"), hash_password("same"));
    }

    #[test]
    fn session_tokens_are_64_hex_chars_with_sha256_hash() {
        let (token, token_hash) = new_session_token();
        assert_eq!(token.len(), 64);
        assert!(token.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(token_hash.len(), 64);
        assert_ne!(token, token_hash);
        // Deterministic: same token always hashes the same.
        let digest = Sha256::digest(token.as_bytes());
        assert_eq!(
            token_hash,
            digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
    }

    #[test]
    fn username_validation_rules() {
        assert_eq!(validate_username("john_doe.1").unwrap(), "john_doe.1");
        assert_eq!(validate_username("  JohnDoe ").unwrap(), "johndoe");
        assert!(validate_username("a").is_err());
        let long = "x".repeat(33);
        assert!(validate_username(&long).is_err());
        assert!(validate_username("has space").is_err());
        assert!(validate_username("emoji🎉").is_err());
        // SQL metacharacters are rejected by the charset rule.
        assert!(validate_username("evil'; DROP TABLE users;--").is_err());
    }

    #[test]
    fn password_minimum_length() {
        assert!(check_password("1234567").is_err());
        assert!(check_password("12345678").is_ok());
    }
}
