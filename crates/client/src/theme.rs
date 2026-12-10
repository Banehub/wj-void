//! The Void's visual identity: a near-black "abyss" palette with a violet
//! accent and a teal secondary, on a consistent 8px spacing grid.
//!
//! Display font: Cinzel Decorative Bold, bundled from Google Fonts under the
//! SIL Open Font License (see `assets/fonts/OFL.txt`). It is embedded via
//! `include_bytes!` and registered at startup; if loading ever fails, iced
//! logs and falls back to the system default — nothing here can panic.

use std::sync::atomic::{AtomicBool, Ordering};

use iced::Color;

/// App background — near-black with the faintest cool cast.
pub const BACKGROUND: Color = Color::from_rgb(0.020, 0.020, 0.027); // #050507
/// Guild-drawer / rail background — one step darker than surface.
pub const RAIL: Color = Color::from_rgb(0.031, 0.031, 0.047); // #08080c
/// Input and card surfaces.
pub const SURFACE: Color = Color::from_rgb(0.043, 0.043, 0.071); // #0b0b12
/// Primary text.
pub const TEXT: Color = Color::from_rgb(0.859, 0.871, 0.882); // #dbdee1
/// Muted/secondary text.
pub const MUTED: Color = Color::from_rgb(0.580, 0.608, 0.643); // #949ba4
/// Dimmest text tier — placeholders, timestamps, empty-state copy.
// Green channel written at full precision (81/255): the rounded 0.318 trips
// clippy's approx_constant lint against FRAC_1_PI.
pub const DIM: Color = Color::from_rgb(0.333, 0.317647, 0.420); // #55516b
/// Accent — the signature muted violet.
pub const ACCENT: Color = Color::from_rgb(0.408, 0.376, 0.741); // #6860bd
/// Brighter accent for focus rings and active states.
pub const ACCENT_BRIGHT: Color = Color::from_rgb(0.702, 0.612, 1.000); // #b39cff
/// Teal secondary — links, positive accents, orb variation.
pub const TEAL: Color = Color::from_rgb(0.490, 0.847, 0.784); // #7dd8c8
/// Destructive / errors.
pub const DANGER: Color = Color::from_rgb(0.929, 0.259, 0.271); // #ed4245
/// Success / live.
pub const POSITIVE: Color = Color::from_rgb(0.341, 0.949, 0.529); // #57f287
/// Reconnecting state for the status orb — the palette's only amber. The
/// design doc pins the orb to exactly two states (green live / amber
/// reconnecting); there is no red "offline" because net.rs retries forever.
pub const AMBER: Color = Color::from_rgb8(240, 178, 60); // #f0b23c

/// The spacing grid: every gap and padding is a multiple of this.
/// f32 because iced's `Pixels` only converts from float/integer pixel types.
pub const GAP: f32 = 8.0;

/// Embedded display-font bytes (Cinzel Decorative Bold, OFL). Registered at
/// startup through `Application::font`; see [`display_font`].
pub const DISPLAY_FONT_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/fonts/CinzelDecorative-Bold.ttf"
));

/// Set once `main` has handed the font bytes to iced. A plain intent flag:
/// iced loads fonts lazily and degrades on its own if a face is unusable.
static FONTS_REGISTERED: AtomicBool = AtomicBool::new(false);

/// Records that the bundled display font was registered. Called once from
/// `main` before the app runs; idempotent.
pub fn mark_fonts_registered() {
    FONTS_REGISTERED.store(true, Ordering::Relaxed);
}

/// The display-font handle for wordmarks, guild names and author names.
/// Returns `None` when fonts were never registered so callers fall back to
/// the system default — the graceful-degradation path, never a panic.
pub fn display_font() -> Option<iced::Font> {
    if FONTS_REGISTERED.load(Ordering::Relaxed) {
        // The bundled face is Bold-only; asking for the default Normal weight
        // makes some font matchers reject the family and fall back to system
        // sans, so request the weight that actually exists.
        let mut font = iced::Font::with_name("Cinzel Decorative");
        font.weight = iced::font::Weight::Bold;
        Some(font)
    } else {
        None
    }
}

/// A stable per-user hue for guild orbs. The full `user_id % 360` circle is
/// compressed into the teal→violet family band so every orb stays inside the
/// palette mood while still varying between users.
pub fn orb_color(user_id: i64) -> Color {
    // Teal (#7dd8c8) sits near 169°, violet (#6860bd) near 245°; compress the
    // id circle into that band so orbs read as one family. Saturation and
    // lightness are pinned to the palette's mid-mood values.
    const TEAL_HUE: f32 = 170.0;
    const VIOLET_HUE: f32 = 255.0;
    let t = ((user_id as u64 % 360) as f32) / 360.0;
    let hue = TEAL_HUE + t * (VIOLET_HUE - TEAL_HUE);
    hsl_to_rgb(hue, 0.45, 0.60)
}

/// HSL → RGB, all components in `0.0..=1.0`, hue in degrees.
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color::from_rgb(r1 + m, g1 + m, b1 + m)
}

#[cfg(test)]
mod tests {
    use super::orb_color;

    /// Hue in degrees recovered from an iced `Color` (components 0..1).
    fn hue(c: &iced::Color) -> f32 {
        let max = c.r.max(c.g).max(c.b);
        let min = c.r.min(c.g).min(c.b);
        let d = max - min;
        if d < 1e-6 {
            return 0.0;
        }
        let h = if max == c.r {
            (c.g - c.b) / d
        } else if max == c.g {
            2.0 + (c.b - c.r) / d
        } else {
            4.0 + (c.r - c.g) / d
        };
        let mut h = h * 60.0;
        if h < 0.0 {
            h += 360.0;
        }
        h
    }

    #[test]
    fn orb_color_is_deterministic() {
        assert_eq!(orb_color(42), orb_color(42));
        // Same residue class ⇒ same orb, regardless of absolute id.
        assert_eq!(orb_color(0), orb_color(360));
    }

    #[test]
    fn orb_colors_stay_within_the_violet_teal_family() {
        for id in 0..50i64 {
            let h = hue(&orb_color(id));
            assert!(
                (165.0..=260.0).contains(&h),
                "id {id} produced out-of-family hue {h:.1}"
            );
        }
    }
}
