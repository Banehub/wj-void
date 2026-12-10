//! Release info served at `GET /api/version`. The VPS deploy script writes a
//! small JSON file (`{client_version, download_url}`) after each successful
//! deploy; clients poll the endpoint and show an "Update ready" notice when
//! their own version is older.

use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ReleaseInfo {
    pub client_version: Option<String>,
    pub download_url: Option<String>,
}

/// Tolerant parse of the release-info file's contents. Empty or malformed
/// input is an `Err`; the route answers those with all-null fields (and a
/// log line) so a bad file can never take the endpoint down.
pub fn parse_release_info(raw: &str) -> Result<ReleaseInfo, String> {
    if raw.trim().is_empty() {
        return Err("release info file is empty".to_string());
    }
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("malformed JSON: {e}"))?;
    let field = |key: &str| value.get(key).and_then(|v| v.as_str()).map(str::to_string);
    Ok(ReleaseInfo {
        client_version: field("client_version"),
        download_url: field("download_url"),
    })
}
