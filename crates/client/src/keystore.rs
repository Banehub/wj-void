//! Local persistence for this device's X25519 E2EE identity. The secret key
//! never leaves the machine: it is written to the platform config directory
//! (0600 on unix) and only ever used to unseal messages addressed to us.

use std::path::{Path, PathBuf};

use shared::IdentityKey;

/// Platform config directory: `%APPDATA%\the-void` on Windows,
/// `$XDG_CONFIG_HOME/the-void` (or `~/.config/the-void`) elsewhere.
pub(crate) fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|b| b.join("the-void"))
}

pub fn default_identity_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("identity.json"))
}

/// Loads the device identity from `path`, generating and saving a fresh one
/// when none exists yet. A corrupt or unreadable file is moved aside as
/// `<name>.corrupt` and replaced — old ciphertexts become unreadable, but
/// the app stays usable.
pub fn load_or_create_at(path: &Path) -> Result<IdentityKey, String> {
    if path.exists() {
        match std::fs::read_to_string(path) {
            Ok(raw) => match serde_json::from_str::<IdentityKey>(&raw) {
                Ok(identity) => return Ok(identity),
                Err(err) => tracing::warn!("identity file corrupt ({err}); starting fresh"),
            },
            Err(err) => tracing::warn!("cannot read identity file: {err}; starting fresh"),
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let backup = path.with_file_name(format!(
            "{}.corrupt-{stamp}.json",
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("identity")
        ));
        let _ = std::fs::rename(path, backup);
    }

    let identity = IdentityKey::generate();
    save_at(path, &identity)?;
    Ok(identity)
}

/// The default-location entry point used by the runtime.
pub fn load_or_create() -> Result<IdentityKey, String> {
    let path = default_identity_path().ok_or("no platform config directory found")?;
    load_or_create_at(&path)
}

fn save_at(path: &Path, identity: &IdentityKey) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(identity).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "void-keystore-{name}-{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn first_run_generates_and_persists() {
        let path = temp_path("first");
        let first = load_or_create_at(&path).expect("generate");
        assert!(path.exists(), "identity file written");
        // Second load returns the same identity (not a fresh one).
        let second = load_or_create_at(&path).expect("load");
        assert_eq!(first, second);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn corrupt_file_is_replaced_and_preserved() {
        let path = temp_path("corrupt");
        std::fs::write(&path, "{not json").expect("write garbage");
        let identity = load_or_create_at(&path).expect("fresh identity after corruption");
        assert!(path.exists());
        assert_eq!(
            load_or_create_at(&path).expect("reload"),
            identity,
            "the new identity persists"
        );
        let kept = std::fs::read_to_string(&path).expect("readable");
        let parsed: IdentityKey = serde_json::from_str(&kept).expect("valid json now");
        assert_eq!(parsed, identity);
        std::fs::remove_file(&path).ok();
    }
}
