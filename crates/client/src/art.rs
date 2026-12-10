//! Compile-time embedded void sprites. The constants are raw PNG byte
//! streams; the accessor functions wrap each in a cached iced handle so
//! per-frame view code never re-decodes an image.

use std::sync::OnceLock;

/// Lensed black hole — login hero.
pub const LOGIN_HERO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/art/login_hero.png"
));
/// Single tapered tentacle curl — corner accents and drawer motif.
pub const TENTACLE_CURL: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/art/tentacle_curl.png"
));
/// Almond-shaped eldritch eye — empty-channel state.
pub const EYE_OPEN: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/art/eye_open.png"
));
/// Opaque near-black starfield — login backdrop.
pub const STARFIELD: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/art/starfield.png"
));
/// Opaque near-black field with faint violet/teal nebula veils — main-screen
/// depth layer behind the message column.
pub const NEBULA: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/art/nebula.png"
));

/// `Handle::from_bytes` mints a fresh cache id per call, so building one per
/// frame would re-decode every frame; each sprite gets exactly one cached
/// handle for the process lifetime instead.
fn cached(
    bytes: &'static [u8],
    slot: &'static OnceLock<iced::widget::image::Handle>,
) -> iced::widget::Image {
    let handle = slot.get_or_init(|| iced::widget::image::Handle::from_bytes(bytes));
    iced::widget::Image::new(handle.clone())
}

static HERO_HANDLE: OnceLock<iced::widget::image::Handle> = OnceLock::new();
static CURL_HANDLE: OnceLock<iced::widget::image::Handle> = OnceLock::new();
static EYE_HANDLE: OnceLock<iced::widget::image::Handle> = OnceLock::new();
static STARS_HANDLE: OnceLock<iced::widget::image::Handle> = OnceLock::new();
static NEBULA_HANDLE: OnceLock<iced::widget::image::Handle> = OnceLock::new();

pub fn login_hero() -> iced::widget::Image {
    cached(LOGIN_HERO, &HERO_HANDLE)
}
pub fn tentacle_curl() -> iced::widget::Image {
    cached(TENTACLE_CURL, &CURL_HANDLE)
}
pub fn eye_open() -> iced::widget::Image {
    cached(EYE_OPEN, &EYE_HANDLE)
}
pub fn starfield() -> iced::widget::Image {
    cached(STARFIELD, &STARS_HANDLE)
}
pub fn nebula() -> iced::widget::Image {
    cached(NEBULA, &NEBULA_HANDLE)
}
