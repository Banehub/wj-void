# Sprite provenance

All four sprites were generated through the owner's authenticated Codex
connection (codex-cli 0.174.0, `codex exec`, model `gpt-6.1-terra`) on
2026-12-10/11 UTC, from the verbatim prompts in `PROMPTS.md` in this
directory. Generated for this project; no third-party rights claimed.
Each output was resampled (HighQualityBicubic) to its intended size so the
bundled bytes match `tests/art_assets.rs` exactly.

- `login_hero.png` — lensed black hole with violet photon ring and amber
  accretion smear; transparent background; intended 1024x1024.
- `tentacle_curl.png` — single tapered tentacle curl rising from the
  bottom-left corner; transparent background; intended 512x512.
- `eye_open.png` — almond-shaped eldritch eye; transparent background;
  intended 512x288.
- `starfield.png` — opaque near-black (#050507) tileable starfield;
  intended 1024x1024.
- `nebula.png` — opaque near-black (#050507) field with faint violet/teal
  nebula veils and one faint star cluster; main-screen depth layer added in
  the second "stunning" visual pass; intended 1024x1024. Generated via the
  same `codex exec` route (session 01a2620d-23d7-7400-9106-19842bd699e7).