//! The Void's visual identity: a near-black dark palette with a subtle
//! violet accent, on a consistent 8px spacing grid.

use iced::Color;

/// App background — near-black, slightly warm.
pub const BACKGROUND: Color = Color::from_rgb(0.118, 0.122, 0.133); // #1e1f22
/// Sidebar / rail background — one step darker.
pub const SIDEBAR: Color = Color::from_rgb(0.102, 0.106, 0.114); // #1a1b1d
/// Input and card surfaces.
pub const SURFACE: Color = Color::from_rgb(0.220, 0.227, 0.251); // #383a40
/// Primary text.
pub const TEXT: Color = Color::from_rgb(0.859, 0.871, 0.882); // #dbdee1
/// Muted/secondary text.
pub const MUTED: Color = Color::from_rgb(0.580, 0.608, 0.643); // #949ba4
/// Accent — a muted violet, kept subtle (The Void's own identity).
pub const ACCENT: Color = Color::from_rgb(0.408, 0.376, 0.741); // #6860bd
/// Unread badge / errors.
pub const DANGER: Color = Color::from_rgb(0.929, 0.259, 0.271); // #ed4245
/// Success / online.
pub const POSITIVE: Color = Color::from_rgb(0.341, 0.949, 0.529); // #57f287

/// The spacing grid: every gap and padding is a multiple of this.
/// f32 because iced's `Pixels` only converts from float/integer pixel types.
pub const GAP: f32 = 8.0;
