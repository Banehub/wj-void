use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub database_url: Option<String>,
    pub session_ttl_days: u32,
    pub rate_limit_max: u32,
    /// Server-to-client ping interval; overridable for tests.
    pub heartbeat_secs: u64,
    /// JSON file served (tolerantly) at `GET /api/version`; written by the
    /// VPS deploy script. Absent file → nulls, never an error.
    pub release_info_path: String,
}

impl Config {
    /// Pure parsing from a map — `from_env` delegates here so tests never
    /// mutate process env.
    pub fn from_map(map: &HashMap<String, String>) -> Config {
        let get = |key: &str| map.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
        let parse_u32 = |key: &str, default: u32| {
            get(key)
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(default)
        };
        Config {
            bind: get("VOID_BIND").unwrap_or("0.0.0.0:8790").to_string(),
            database_url: get("DATABASE_URL").map(|v| v.to_string()),
            session_ttl_days: parse_u32("SESSION_TTL_DAYS", 30),
            rate_limit_max: parse_u32("RATE_LIMIT_MAX", 30),
            heartbeat_secs: get("VOID_HEARTBEAT_SECS")
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(shared::HEARTBEAT_INTERVAL_SECS),
            release_info_path: get("VOID_RELEASE_INFO")
                .map(str::to_string)
                .unwrap_or_else(|| "/opt/void/release-info.json".to_string()),
        }
    }

    pub fn from_env() -> Config {
        Config::from_map(&std::env::vars().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_apply_when_keys_missing() {
        let c = Config::from_map(&HashMap::new());
        assert_eq!(c.bind, "0.0.0.0:8790");
        assert_eq!(c.session_ttl_days, 30);
        assert_eq!(c.rate_limit_max, 30);
        assert!(c.database_url.is_none());
    }

    #[test]
    fn overrides_are_read_and_invalid_values_fall_back_to_defaults() {
        let mut m = HashMap::new();
        m.insert("VOID_BIND".to_string(), "127.0.0.1:1234".to_string());
        m.insert("DATABASE_URL".to_string(), "mysql://x/y".to_string());
        m.insert("SESSION_TTL_DAYS".to_string(), "7".to_string());
        m.insert("RATE_LIMIT_MAX".to_string(), "not-a-number".to_string());
        let c = Config::from_map(&m);
        assert_eq!(c.bind, "127.0.0.1:1234");
        assert_eq!(c.database_url.as_deref(), Some("mysql://x/y"));
        assert_eq!(c.session_ttl_days, 7);
        assert_eq!(c.rate_limit_max, 30);
    }

    #[test]
    fn blank_values_count_as_missing() {
        let mut m = HashMap::new();
        m.insert("VOID_BIND".to_string(), "   ".to_string());
        m.insert("DATABASE_URL".to_string(), String::new());
        let c = Config::from_map(&m);
        assert_eq!(c.bind, "0.0.0.0:8790");
        assert!(c.database_url.is_none());
    }
}
