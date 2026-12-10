# The Void — sprite generation prompts

Owner runs these through their authenticated Codex connection (models
`gpt-6.1-terra` or `gpt-6-luna`). One generation call per asset. After each
generation, copy the resulting PNG into this directory under the **exact**
filename given, then check it off.

Style anchor used in every prompt below — keep it verbatim so the four
sprites read as one family: dark cosmic-horror UI art for a chat app called
The Void; palette near-black `#050507`, violet accents `#6860bd` / `#b39cff`,
teal secondary `#7dd8c8`; clean vector-like rendering; absolutely no text,
letters, watermarks or logos anywhere in the image.

Checklist before handing back:

- [ ] `login_hero.png` — 1024×1024, transparent background
- [ ] `tentacle_curl.png` — 512×512, transparent background
- [ ] `eye_open.png` — 512×288, transparent background
- [ ] `starfield.png` — 1024×1024, opaque `#050507`
- [x] `nebula.png` — 1024×1024, opaque `#050507` (second "stunning" pass)
- [ ] Each file > 10 KB and starts with PNG magic bytes `89 50 4E 47`
- [ ] If your generator only emits square images, produce the eye on a square
      canvas anyway and say so — placement adapts; do not letterbox or pad.

---

## 1. login_hero.png

> Generate a 1024x1024 PNG with a fully transparent background. Subject: a
> lensed black hole floating in deep space, centered with generous margin
> around it. Pure-black event-horizon core occupying the middle third; a thin,
> razor-bright violet photon ring hugging the core (color #b39cff); a warm
> amber accretion smear sweeping across one side of the core like a tilted
> disk seen edge-on (muted amber #ffc478 at low opacity, blurred); faint
> gravitational-lensing arc of starlight above and below the core; a sparse
> scattering of tiny stars around the outside. Mood: elegant, ominous, quiet —
> cosmic horror, not cartoon. Dark cosmic-horror UI art for a chat app called
> The Void; palette near-black #050507, violet accents #6860bd / #b39cff, teal
> secondary #7dd8c8; clean vector-like rendering; absolutely no text, letters,
> watermarks or logos anywhere in the image.

## 2. tentacle_curl.png

> Generate a 512x512 PNG with a fully transparent background. Subject: a
> single tapered tentacle curl rising from the bottom-left corner of the
> canvas, curving up and inward toward the center-right, tip ending in a tight
> spiral. Deep violet (#6860bd) at the base fading smoothly to pale luminous
> violet (#b39cff) at the tip; exactly four small round suckers along the
> inner curve, decreasing in size toward the tip; a few bioluminescent dots
> floating near the tip. Organic, smooth silhouette, no sharp spikes. Mood:
> restrained eldritch — one limb, mostly out of frame. Dark cosmic-horror UI
> art for a chat app called The Void; palette near-black #050507, violet
> accents #6860bd / #b39cff, teal secondary #7dd8c8; clean vector-like
> rendering; absolutely no text, letters, watermarks or logos anywhere in the
> image.

## 3. eye_open.png

> Generate a 512x288 PNG with a fully transparent background. Subject: a
> single almond-shaped eldritch eye, centered, slightly asymmetric so it feels
> alive rather than stamped. Violet iris (#6860bd) with radial fiber texture,
> a pale luminous pupil (#dbdee1) with a soft inner glow, thin bioluminescent
> rim around the almond opening (#7dd8c8 at low opacity), two faint tendril
> wisps at the outer corners suggesting lids made of depth rather than skin.
> No sclera white — the "white" is darkness. Mood: watching, patient,
> unhurried. Dark cosmic-horror UI art for a chat app called The Void;
> palette near-black #050507, violet accents #6860bd / #b39cff, teal
> secondary #7dd8c8; clean vector-like rendering; absolutely no text, letters,
> watermarks or logos anywhere in the image.

## 4. starfield.png

> Generate a 1024x1024 PNG, OPAQUE, filled edge-to-edge with near-black
> #050507. Overlay a sparse tileable starfield: about 120 stars of 1-2 pixels,
> colors split between pale violet (#b39cff), teal (#7dd8c8) and white, each
> at 0.2-0.5 alpha, randomly distributed with no clusters, no nebulae, no
> gradients, no large glows. Stars must wrap seamlessly across the tile edges
> (a star touching an edge continues on the opposite edge). Mood: the quiet
> dark behind everything else. No text, letters, watermarks or logos.

## 5. nebula.png (second "stunning" pass — main-screen depth layer)

> Generate a 1024x1024 PNG, OPAQUE, filled edge-to-edge with near-black
> #050507. Overlay extremely subtle cosmic depth: three or four vast, soft
> nebula veils in deep violet (#6860bd) and teal (#7dd8c8) at no more than
> 0.08 alpha each, drifting diagonally across the field like smoke seen
> through glass; one faint cluster of tiny 1-pixel stars in the upper-right
> quadrant at 0.3 alpha; everything else pure near-black. No text, letters,
> watermarks or logos. Mood: the quiet abyss behind a chat interface —
> barely-there depth, never busy.