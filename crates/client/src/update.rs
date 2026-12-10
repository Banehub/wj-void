//! Update-check logic: compare the running client's version against the
//! server-reported latest (`GET /api/version`) and surface an
//! "Update ready" notice. Notification-only in v1 — no silent install,
//! since artifacts are unsigned.

use std::time::Duration;

use tokio::sync::mpsc;

use crate::app::Msg;

/// How often to re-check for updates while the app is open.
const CHECK_INTERVAL: Duration = Duration::from_secs(3600);

/// True when `latest` is strictly newer than `current`. Unparseable versions
/// on either side mean "no update" — never nag, never panic.
pub fn update_needed(current: &str, latest: &str) -> bool {
    match (
        semver::Version::parse(current),
        semver::Version::parse(latest),
    ) {
        (Ok(current), Ok(latest)) => latest > current,
        _ => false,
    }
}

/// One check: fetch `/api/version`, compare, and emit `Msg::UpdateAvailable`
/// when a newer client exists. Best-effort — network errors are ignored.
pub async fn check_for_update(base: String, msg_tx: mpsc::UnboundedSender<Msg>) {
    let res = reqwest::Client::new()
        .get(format!("{base}/api/version"))
        .send()
        .await;
    let Ok(res) = res else { return };
    if !res.status().is_success() {
        return;
    }
    let Ok(body) = res.json::<serde_json::Value>().await else {
        return;
    };
    let Some(latest) = body["client_version"].as_str() else {
        return; // server has no release info yet
    };
    let current = env!("CARGO_PKG_VERSION");
    if update_needed(current, latest) {
        let _ = msg_tx.send(Msg::UpdateAvailable {
            version: latest.to_string(),
            download_url: body["download_url"].as_str().map(str::to_string),
        });
    }
}

/// Check at startup, then hourly for the life of the process.
pub async fn ticker(base: String, msg_tx: mpsc::UnboundedSender<Msg>) {
    loop {
        check_for_update(base.clone(), msg_tx.clone()).await;
        tokio::time::sleep(CHECK_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::update_needed;

    #[test]
    fn newer_version_triggers_update() {
        assert!(update_needed("0.1.0", "0.2.0"));
        assert!(update_needed("0.1.0", "1.0.0"));
        assert!(update_needed("1.0.0", "1.0.1"));
    }

    #[test]
    fn same_or_older_never_triggers() {
        assert!(!update_needed("0.1.0", "0.1.0"));
        assert!(!update_needed("0.2.0", "0.1.0"));
    }

    #[test]
    fn unparseable_versions_are_tolerated() {
        // Garbage from either side must not nag the user or panic.
        assert!(!update_needed("garbage", "0.2.0"));
        assert!(!update_needed("0.1.0", ""));
        assert!(!update_needed("", "0.2.0"));
    }
}
