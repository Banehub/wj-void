# Design: Self-hosted Discord replacement in Rust

Date: 2026-12-10
Status: Draft, pending owner approval

## Intent and why

Build **The Void** — a Discord replacement that the owner and his friends use daily, then slowly release publicly as a "no bullshit" competitor to Discord. The core pitch: **fast, lightweight, native desktop apps** (tens of MB RAM, not hundreds), self-hosted on infrastructure the owner controls, with no Electron/webview bloat anywhere in the stack.

Everything is written in Rust: server, client, protocol.

## Goals

- Text channels very much like Discord: servers (guilds), text channels, persistent message history, member lists.
- Voice channels with push-to-talk and voice activity.
- Video (camera) and screensharing in voice channels.
- Unique logins and usernames; accounts stored server-side.
- Native installed apps for Windows, macOS, and Linux — pure Rust rendering, no embedded browser.
- Beautiful, polished UI (dark theme first) that feels fast; low RAM usage is an explicit selling point.
- Deployable on the owner's existing VPS at friends scale (hundreds of users), with a path to public release.

## Non-goals (for now)

- No PWA or web-delivered client; no webview inside the app (hard constraint from owner).
- No mobile clients.
- No bots API, payments/monetization, or Nitro-style features in v1.
- No multi-region or multi-server scaling in v1 — one box, done well.
- DMs are deferred until after public launch readiness (not in phases 0–3; revisit in phase 4+).
- No push delivery while the app is closed: desktop notifications fire only while it runs — this stack has no push service. Revisit with a relay post-launch if it hurts.
- No application-layer end-to-end encryption for text in v1: transport TLS plus WebRTC's built-in DTLS-SRTP (voice/video media is encrypted by design); self-hosting provides data sovereignty. Ratchet-based E2EE stays possible later because envelopes are versioned, but live history would not retroactively encrypt. *(Owner may veto before approval.)*

## Anti-goals (would make this a failure)

- An app that feels like an Electron clone: high RAM, slow startup, sluggish scrolling.
- Months of framework experimentation without friends actually using it.
- Data loss: message history must survive restarts, deploys, and crashes.
- A client that can't get voice/video through real-world NATs.

## Constraints

- **Server:** shared Ubuntu 24.04 VPS (`Cloud.co.za-Web` SSH alias): 4 cores, ~8 GB RAM (~4.4 GB free), 65 GB disk. It also runs production mail (postfix/dovecot/rspamd), MySQL, Docker, nginx, and node apps. Our deployment must be resource-capped and must not disturb existing services. Bandwidth, not CPU, is the likely media constraint.
- **Database:** reuse the server's existing MySQL rather than adding a new database service.
- **Client:** pure Rust UI only. Ruled out: Tauri (webview), Dioxus desktop (webview-based), Slint (C++ core, commercial licensing). egui remains a fallback if iced proves unable to deliver the required UX.
- **OSes:** Windows, macOS, Linux installers from day one of packaging work.

## Approaches considered

1. **Tauri 2** — native installers, Rust core, webview UI. Rejected by owner: "no website or browser inside an app", low-RAM priority.
2. **egui/eframe** — lightest option, immediate mode. Rejected as primary: immediate-mode fights Discord-like retained UX (virtualized lists, focus, overlays). Kept as fallback.
3. **Pure Rust with iced** — chosen. GPU-rendered (wgpu), Elm architecture suits chat UIs, external-texture support for video frames, actively maintained (0.14.0, Dec 2025).
4. Voice/video engine: **str0m** preferred (0.26.0, Nov 2026, very active; Sans-IO style fits our tokio stack); **webrtc** crate (0.21.3, Dec 2026) as fallback. Decision deferred to the phase-0 spike, which tests both against real NAT conditions.

## Architecture

### Workspace layout

Cargo workspace with three crates:

- `server` — axum + tokio backend (REST + WebSocket gateway), MySQL via sqlx.
- `client` — iced desktop app.
- `shared` — protocol types (serde JSON message envelopes with a version field), shared constants.

### Server

- **Auth:** register/login with username + password; argon2id hashing; opaque session tokens persisted in MySQL with expiry; tokens presented on HTTP auth and on WebSocket connect. Rate-limited login attempts.
- **Realtime:** one WebSocket per connected client through the gateway: message create/edit/delete events, presence, typing indicators, and WebRTC signaling (SDP/ICE exchange) for voice/video. Protocol is versioned from day one so clients and server evolve independently.
- **HTTP API:** register, login, bootstrap (user's servers/channels), paginated message history, attachment upload/download.
- **Data model (initial):** users, sessions, guilds, channels, messages, guild_memberships, roles/permissions (phase 4), attachments metadata. Migrations checked into the repo and applied on deploy.
- **Attachments:** stored on local disk under a dedicated directory with per-message size caps (proposal: 8 MB default, builder may tune). Disk is finite (65 GB shared box) — caps and later cleanup are mandatory, not optional. Object storage is a later option.
- **Voice/video topology:** WebRTC. Phase 1–3 use peer-to-peer mesh within a voice channel (practical up to ~6–8 participants); screenshare is an additional video track. A proper SFU is a later phase, as a separate component, when public scale demands it.
- **NAT traversal:** coturn deployed on the VPS (UDP relay range, e.g. 49152–49999 or narrower; auth via short-lived credentials issued by our server). TURN/TLS fallback for hostile networks.
- **Domain & TLS:** served on `void.devcrafthouse.com` behind Cloudflare (owner has a CF API key; subdomain follows the app name, The Void). HTTP/WebSocket traffic goes through the Cloudflare proxy (orange cloud): it absorbs bandwidth (critical for the shared-box constraint) and can cache attachments. WebSocket keepalive pings must stay under Cloudflare's idle timeout (~100 s) — use a ≤30 s ping interval. Origin TLS via Cloudflare origin certificate or certbot.
- **TURN exposure:** Cloudflare's free proxy does not carry raw UDP, so coturn gets its own DNS-only (grey-cloud) A record with dedicated UDP/TCP relay ports pointed directly at the VPS. Revisit if CF Spectrum or a managed TURN service becomes viable at public scale.
- **Deployment:** systemd service, resource-capped (systemd `MemoryMax`), log to journald. **Nightly mysqldump backup cron from phase 1** — before friends' data accumulates.

### Client

- **UI:** iced with a custom theme: dark by default, Discord-like layout (server rail, channel sidebar, chat pane, member list, user panel at bottom). Beauty is a goal: consistent spacing/typography, smooth hover/press states, no default-theme look.
- **Performance/low RAM targets:** virtualized message list (render visible window + buffer only), avatars loaded lazily with an LRU memory cache, target idle RSS in the tens of MB (measure in spike; hard budget set there). Startup under ~2 s on modest hardware.
- **Video rendering:** decoded frames uploaded as wgpu textures into iced via its external-texture/custom-widget support (exact API to be confirmed during the spike; this is the riskiest UI piece).
- **Voice:** Opus encode/decode through the chosen WebRTC engine; push-to-talk plus voice-activity detection; noise suppression deferred.
- **Concurrency:** tokio runtime for WebSocket and WebRTC tasks, bridged into iced's update loop via commands/subscriptions.
- **Packaging:** cargo-dist producing Windows (MSI or NSIS), macOS (DMG; notarization requires an Apple Developer account — owner cost/decision before public release), Linux (AppImage + deb). Update *notifications* ship in phase 1 (below); silent auto-install stays a phase-4+ decision.

### Updates & deployment (owner-requested 2026-12-10)

- **Server updates are branch-triggered and built on the VPS:** pushing to the `deploy` branch updates the production server. A small poller on the VPS (systemd timer, every 2 minutes, `flock`-guarded) fetches origin; when `origin/deploy` is ahead of the deployed SHA it checks out, runs `cargo build --release` under resource caps (nice + systemd MemoryMax so mail services are not disturbed), verifies the new binary boots and `/healthz` passes, swaps binaries atomically keeping the previous one for rollback, and restarts the service (migrations auto-run at boot). No inbound webhook or exposed endpoint is needed; the VPS authenticates to GitHub with an SSH deploy key (read-only) — owner adds the generated public key as a repo deploy key.
- **Client update notifications:** the deploy script writes `/opt/void/release-info.json` (`{client_version, download_url}`) from the deployed commit's workspace version. The server exposes `GET /api/version`; clients check it at startup and hourly and, when the server version is newer, show an in-app dialog/banner — "Update ready" — with a button that opens the download URL. Notification-only in v1: no silent install (no signing budget); users install the new build themselves.

### Protocol

serde JSON over WebSocket for v1 (simplicity and debuggability); binary framing only if profiling shows a need. Every envelope carries a protocol version; server rejects mismatched versions with a clear error.

## Phases

0. **Spike (throwaway, no polish):** two machines join a voice call through coturn on the VPS; one video tile rendered inside an iced window. Tests both str0m and webrtc crates against real NAT conditions, confirms iced's texture API, and measures client RAM. Outcome decides the WebRTC engine and sets the RAM budget. Spike code is discarded or kept only as reference.
1. **Text MVP:** accounts, guilds/channels, persistent messages over WebSocket; per-user/per-channel read state in the schema from day one (unread badges — adding it later means migrating live data); FULLTEXT index on `messages` from day one (search UI lands in phase 2); reactions and inline image rendering; desktop notifications while the app runs; MySQL schema + migrations, backup cron, nginx TLS deploy, cargo-dist installers for all three OSes. Friends start using it here. Threads, embeds, and link previews are deferred until after launch.
2. **Voice + screenshare:** join/leave voice channels, PTT + VAD, screenshare track (video-only first; system audio — WASAPI loopback on Windows, ScreenCaptureKit on macOS, PipeWire monitor on Linux — is a fast follow right after this phase, since an extra track is additive), speaking indicators, message search UI over the phase-1 FULLTEXT index.
3. **Video:** camera tiles with grid layout in voice channels.
4. **Public readiness:** invite-only public launch with capacity limits (owner decision) — invite codes gate registration and joining until capacity allows opening up; plus roles/permissions, moderation (kick/ban), rate limiting, attachment caps enforcement, auto-update, anti-abuse basics. Invite management (create/revoke/list) should land early in this phase since it gates the launch itself. Later: SFU, DMs, mobile evaluation.

## Left to the builder

- Exact crate versions at implementation time (verify current releases; figures above are as of 2026-12-10).
- Which WebRTC engine wins the spike; DB migration tooling (sqlx-cli vs refinery); coturn config specifics and port allocation on the shared box.
- Visual design language details (must be beautiful; dark theme first).
- Attachment size cap defaults and avatar/emoji storage layout.

## Open risks

- **WebRTC in pure Rust is the biggest technical risk** — mitigated by making it phase 0, before any UI investment.
- **iced video texture support maturity** unconfirmed — spike validates; worst case ships audio-first voice with video trailing.
- **Shared-box bandwidth:** TURN relays consume server upstream; mesh topology keeps most audio P2P, but public growth may require a media box or SFU sooner than expected.
- **Single box = single point of failure:** backups from phase 1; restore procedure written down before friends depend on it.
- **macOS notarization / Windows signing costs** for public distribution — owner decisions, flagged early so they don't block phase 4.

## Owner decisions (resolved 2026-12-10)

- **Domain:** `void.devcrafthouse.com` behind Cloudflare; owner has a CF API key. Needed at phase-1 deploy.
- **App name:** **The Void** (resolved 2026-12-10).
- **Signing/notarization:** no budget for now; a Mac device is available for builds (universal binaries possible). Consequence: macOS apps ship un-notarized, so Gatekeeper friction on first launch (documented workaround for friends); Windows ships unsigned, so SmartScreen warnings. Acceptable for the invite-only friends phase; revisit costs before an open public release.
- **Public launch strategy:** invite-only with capacity limits so the platform can scale properly (reflected in phase 4).