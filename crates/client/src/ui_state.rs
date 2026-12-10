//! Pure UI state machines for the Abyss shell: the edge-hover guild drawer
//! and the one-time first-launch tour. No iced types here — just data and
//! transitions, so both are unit-testable in isolation.

use std::path::Path;

/// Visibility of the guild drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawerState {
    /// Not shown; only the edge hairline affordance renders.
    #[default]
    Hidden,
    /// Surfaced by edge hover while the pointer is inside the zone.
    Peeking,
    /// Pinned open via click or Ctrl+B until Esc or another toggle.
    Pinned,
}

impl DrawerState {
    /// Pointer entered the left-edge zone.
    pub fn edge_enter(self) -> Self {
        match self {
            DrawerState::Hidden => DrawerState::Peeking,
            other => other,
        }
    }
    /// Pointer left the edge zone.
    pub fn edge_leave(self) -> Self {
        match self {
            DrawerState::Peeking => DrawerState::Hidden,
            other => other,
        }
    }
    /// A guild orb (or the drawer itself) was clicked.
    pub fn click(self) -> Self {
        DrawerState::Pinned
    }
    /// Ctrl+B pressed.
    pub fn hotkey(self) -> Self {
        match self {
            DrawerState::Pinned => DrawerState::Hidden,
            _ => DrawerState::Pinned,
        }
    }
    /// Esc pressed.
    pub fn escape(self) -> Self {
        DrawerState::Hidden
    }
}

/// How far the first-launch tour has advanced. Persisted as JSON so a
/// returning user never sees it again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TourProgress {
    pub step: u8,
    pub done: bool,
}

impl TourProgress {
    /// Advance one overlay step (saturating).
    pub fn next(&mut self) {
        self.step = self.step.saturating_add(1);
    }
    /// Mark the tour complete.
    pub fn finish(&mut self) {
        self.done = true;
    }
    /// Load from `path`; missing or corrupt files yield the default.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<TourProgress>(&raw).ok())
            .unwrap_or_default()
    }
    /// Best-effort persist to `path` as `{"step":n,"done":bool}`.
    pub fn save(&self, path: &Path) {
        // The config dir may not exist yet on a fresh install.
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let result = serde_json::to_string(self)
            .map_err(|e| e.to_string())
            .and_then(|json| std::fs::write(path, json).map_err(|e| e.to_string()));
        if let Err(err) = result {
            tracing::warn!("tour progress not saved ({err})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DrawerState, TourProgress};
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "void-ui-state-{name}-{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn edge_enter_from_hidden_peeks_and_is_stable_above() {
        assert_eq!(DrawerState::Hidden.edge_enter(), DrawerState::Peeking);
        assert_eq!(DrawerState::Peeking.edge_enter(), DrawerState::Peeking);
        assert_eq!(DrawerState::Pinned.edge_enter(), DrawerState::Pinned);
    }

    #[test]
    fn edge_leave_hides_peeking_but_never_unpins() {
        assert_eq!(DrawerState::Peeking.edge_leave(), DrawerState::Hidden);
        assert_eq!(DrawerState::Pinned.edge_leave(), DrawerState::Pinned);
        assert_eq!(DrawerState::Hidden.edge_leave(), DrawerState::Hidden);
    }

    #[test]
    fn click_pins_from_hidden_or_peeking() {
        assert_eq!(DrawerState::Hidden.click(), DrawerState::Pinned);
        assert_eq!(DrawerState::Peeking.click(), DrawerState::Pinned);
        assert_eq!(DrawerState::Pinned.click(), DrawerState::Pinned);
    }

    #[test]
    fn hotkey_toggles_between_pinned_and_hidden() {
        assert_eq!(DrawerState::Hidden.hotkey(), DrawerState::Pinned);
        assert_eq!(DrawerState::Pinned.hotkey(), DrawerState::Hidden);
        // Peeking is not pinned, so the toggle lands on Pinned.
        assert_eq!(DrawerState::Peeking.hotkey(), DrawerState::Pinned);
    }

    #[test]
    fn escape_always_hides() {
        for state in [
            DrawerState::Hidden,
            DrawerState::Peeking,
            DrawerState::Pinned,
        ] {
            assert_eq!(state.escape(), DrawerState::Hidden);
        }
    }

    #[test]
    fn tour_round_trips_through_json() {
        let path = temp_path("roundtrip");
        let mut tour = TourProgress {
            step: 2,
            done: false,
        };
        tour.save(&path);
        assert_eq!(TourProgress::load(&path), tour);
        tour.next();
        tour.finish();
        tour.save(&path);
        assert_eq!(
            TourProgress::load(&path),
            TourProgress {
                step: 3,
                done: true
            }
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn tour_load_falls_back_on_missing_or_corrupt_file() {
        let missing = temp_path("missing");
        assert_eq!(TourProgress::load(&missing), TourProgress::default());

        let corrupt = temp_path("corrupt");
        std::fs::write(&corrupt, "{not json").expect("write garbage");
        assert_eq!(TourProgress::load(&corrupt), TourProgress::default());
        std::fs::remove_file(&corrupt).ok();
    }
}
