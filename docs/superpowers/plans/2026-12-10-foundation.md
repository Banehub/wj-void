# The Void — Foundation Implementation Plan (Phase 1 core)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A compiling, runnable foundation of The Void: register/login against MySQL, WebSocket chat with persistence and heartbeats, a pure-Rust iced client shell showing live messages, plus CI/packaging config — enough for friends to start using text channels and for colleagues to begin parallel work.

**Architecture:** Cargo workspace with three crates: `shared` (serde JSON protocol types with a version field), `server` (axum + tokio, sqlx/MySQL, argon2id auth, WS gateway), `client` (iced 0.14 Elm-style app, headless-testable update logic). Voice/video is deliberately out of this plan (phase-0 spike gets its own plan).

**Tech Stack:** Rust stable (pinned via rust-toolchain.toml), axum 0.8, tokio 1, sqlx 0.8 (MySQL runtime), argon2, tower/ServiceExt for handler tests, iced 0.14, reqwest, cargo-dist for release artifacts. Crate versions are floors as of 2026-12-10 — check crates.io for current stable at implementation time and adapt APIs to current docs where they differ.

**Spec:** `docs/superpowers/specs/2026-12-10-discord-replacement-design.md`

**Execution status (2026-12-10):** All foundation tasks complete and verified (`cargo test --workspace` green — 58 tests incl. all DB-gated suites against a real MySQL 8.4 in Docker, clippy `-D warnings` clean workspace-wide, `cargo build --release --workspace` succeeds, `dist plan` validates for both packages; client GUI smoke-tested twice against the running server, including the update-banner path with the server reporting v0.2.0 vs client v0.1.0 — interactive click-through still pending a human at the keyboard). Task 9's push done to the pre-existing origin `Banehub/wj-void`. Only the E2EE crypto layer remains, and its sequencing is an open owner decision: phase-1 core vs immediate phase 1.5 — message content is already opaque ciphertext-ready strings, so either answer works without migration. Note: new users now join a single shared "Welcome" guild (session-lock guarded) so the friend group lands together; per-user guilds would have made cross-user chat impossible.

## Global Constraints

- Pure-Rust client rendering only — no webview, no PWA (hard owner constraint).
- Windows, macOS, Linux support from the packaging task onward; nothing may be Windows-only.
- MySQL is the only database (existing instance on the VPS in prod; docker-compose locally for dev).
- All DB access parameterized (sqlx queries/macros only — never string-formatted SQL).
- Passwords: argon2id only. Session tokens: 32 random bytes, stored server-side as SHA-256 hashes, expiry default 30 days.
- Username rules: 2–32 chars, `[a-z0-9_.]` only, case-insensitively unique (store lowercase). Password minimum length: 8. Message max length: 4000 chars.
- WS heartbeat: server pings every 25 s; clients must answer pings; all intervals < 100 s (Cloudflare idle timeout).
- Protocol envelopes carry `"v": 1`; mismatched version → error, connection refused with code `PROTOCOL_VERSION`.
- Server env config: `VOID_BIND` (default `0.0.0.0:8790`), `DATABASE_URL`, `SESSION_TTL_DAYS` (default 30), `RATE_LIMIT_MAX` (default 30 login attempts / 10 min per IP+username).
- Tests that need a database skip cleanly (with a printed notice) when `VOID_TEST_DATABASE_URL` is unset; pure-logic tests always run. CI runs the full suite with a MySQL service container.
- Every task ends with a commit. Commit messages: conventional style (`feat:`, `test:`, `chore:`, `docs:`).

## Review Focus

The spec implies these failure modes that tasks must pin down:

1. **Hostile/garbage WebSocket input** (oversized frames, invalid JSON/UTF-8, unknown message types) — server must close just that connection with an error, never panic or affect others. Pinned by Task 6's abuse test.
2. **Credential and injection safety** (SQL metacharacters in usernames, timing-safe comparison, expired tokens) — pinned by Task 5's gated DB tests and parameterized-query constraint.
3. **Double-rendered/duplicated messages after reconnect** — client dedupes by `client_msg_id`; pinned by Task 7's update-logic test.
4. **Silent death behind Cloudflare/proxies** — heartbeat interval constant and ping scheduler pinned by Task 2 (constant) and Task 6 (scheduler test with paused time).
5. **Fresh-DB bootstrap failures** (migrations must apply cleanly on an empty MySQL, auto-migrate at startup) — pinned by Task 4's gated migration test.
6. **Unread state loss across restarts/reconnects** — badges must survive reconnects because read state lives server-side; pinned by Task 6's gated Read→unread-count assertions and Task 7's badge-clearing pure tests.
7. **Notification storms / wrong-channel pings** — OS notifications only for messages outside the active channel or while unfocused; pinned by Task 7's `should_notify` unit tests plus the manual smoke checklist.

---

### Task 1: Workspace scaffold + CI

**Files:**
- Create: `Cargo.toml` (workspace root), `rust-toolchain.toml`, `.gitignore`, `crates/shared/Cargo.toml`, `crates/shared/src/lib.rs`, `crates/server/Cargo.toml`, `crates/server/src/main.rs`, `crates/client/Cargo.toml`, `crates/client/src/main.rs`, `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: nothing.
- Produces: workspace members `shared` (lib), `server` (bin `void-server`), `client` (bin `void-client`); CI workflow running fmt/clippy/test on push.

- [ ] **Step 1: Create the workspace manifest**

Root `Cargo.toml`: `[workspace]` with `resolver = "2"`, members = the three crates, and `[workspace.package]` version = `0.1.0`, edition = `2021`. `rust-toolchain.toml`: `channel = "stable"`. `.gitignore`: `/target`, `.env`, `dist/`.

- [ ] **Step 2: Scaffold each crate**

`shared`: lib crate with deps serde (derive), serde_json. `server`: bin crate named `void-server` with tokio (full), axum, sqlx (runtime-tokio, mysql, macros, chrono, uuid), argon2, rand, sha2, tracing, tracing-subscriber, tower; `main.rs` = `fn main() { println!("void-server scaffold"); }` for now. `client`: bin crate named `void-client` with iced = "0.14", tokio, serde, serde_json, reqwest, tokio-tungstenite, futures-util, uuid (v4 feature), notify-rust; `main.rs` = minimal iced program that opens a window titled "The Void" (Application trait impl, ~20 lines).

- [ ] **Step 3: Verify it builds**

Run: `cargo build --workspace`
Expected: success, no errors. Fix compile issues before proceeding.

- [ ] **Step 4: Add CI workflow**

`.github/workflows/ci.yml`: on push/PR to main — matrix os `[ubuntu-latest, windows-latest]`, steps: checkout, rustup toolchain stable + components rustfmt/clippy, `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace` with a MySQL 8 service container exposing `DATABASE_URL` and `VOID_TEST_DATABASE_URL`.

- [ ] **Step 5: Commit**

```bash
git add Cargo.toml rust-toolchain.toml .gitignore crates .github
git commit -m "chore: scaffold cargo workspace with shared/server/client crates and CI"
```

### Task 2: Shared protocol types

**Files:**
- Create: `crates/shared/src/envelope.rs`, `crates/shared/src/messages.rs`, `crates/shared/src/lib.rs` (modify)
- Test: inline `#[cfg(test)]` modules in each file

**Interfaces:**
- Consumes: nothing.
- Produces:
  - `pub const PROTOCOL_VERSION: u16 = 1;` and `pub const HEARTBEAT_INTERVAL_SECS: u64 = 25;`
  - `#[derive(Serialize, Deserialize)] pub struct Envelope { pub v: u16, #[serde(flatten)] pub msg: Message }` where the enums use `#[serde(tag = "type", rename_all = "snake_case")]`, producing flat JSON like `{"v":1,"type":"login","username":"..."}`.
  - `pub enum ClientMessage`: `Register { username, password }`, `Login { username, password }`, `Logout`, `SendMessage { channel_id: i64, content: String, client_msg_id: String }`, `Read { channel_id: i64, last_read_message_id: i64 }`, `Typing { channel_id: i64 }`, `Ping`.
  - `pub enum ServerMessage`: `Ready { user: UserPublic, guilds: Vec<GuildInfo> }`, `Message { id: i64, channel_id: i64, author: UserPublic, content: String, created_at: String, client_msg_id: Option<String> }`, `MessageAck { client_msg_id: String }`, `Typing { user_id: i64, channel_id: i64 }`, `Pong`, `Error { code: String, message: String }`. (No `Session` variant — HTTP login returns `{token, user}` directly; WS auth uses the token query param and the server replies `Ready`.)
  - `pub struct UserPublic { pub id: i64, pub username: String, pub avatar_url: Option<String> }`, `pub struct GuildInfo { pub id: i64, pub name: String, pub channels: Vec<ChannelInfo> }`, `pub struct ChannelInfo { pub id: i64, pub name: String, pub kind: String }`.
  - `pub fn check_version(v: u16) -> Result<(), ServerMessage>` — Err(Error{code:"PROTOCOL_VERSION", ..}) on mismatch.
  - `pub fn parse_envelope(raw: &str) -> Result<(u16, ClientMessage), String>` for the server side; client uses serde directly.

- [ ] **Step 1: Write failing tests**

In `envelope.rs` tests: (a) round-trip — serialize `ServerMessage::Session{..}` to JSON contains `"type":"session"` and `"v":1`, deserialize back equal; (b) unknown `"type"` value fails to deserialize; (c) `check_version(2)` returns Err with code `PROTOCOL_VERSION`; (d) `HEARTBEAT_INTERVAL_SECS < 100`. In `messages.rs` tests: every ClientMessage/ServerMessage variant round-trips through serde_json.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p shared`
Expected: FAIL (types don't exist yet).

- [ ] **Step 3: Implement the types**

Implement exactly the signatures above in `shared`. Use `#[serde(tag = "type", rename_all = "snake_case")]` on both enums; `Envelope { v, #[serde(flatten)] msg }` so JSON is flat: `{"v":1,"type":"login","username":"..."}`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p shared`
Expected: PASS, all tests green.

- [ ] **Step 5: Commit**

```bash
git add crates/shared
git commit -m "feat(shared): versioned protocol envelope and message types"
```

### Task 3: Server config + health endpoint

**Files:**
- Create: `crates/server/src/config.rs`, `crates/server/src/app.rs`, `crates/server/src/main.rs` (modify)
- Test: inline tests in `app.rs` using `tower::ServiceExt::oneshot`

**Interfaces:**
- Consumes: nothing from other tasks yet.
- Produces:
  - `pub struct Config { pub bind: String, pub database_url: Option<String>, pub session_ttl_days: u32, pub rate_limit_max: u32 }` with `Config::from_env() -> Config` reading `VOID_BIND` (default `0.0.0.0:8790`), `DATABASE_URL` (optional — server still boots without DB for health checks; DB-backed routes return 503 when unset), `SESSION_TTL_DAYS` (default 30), `RATE_LIMIT_MAX` (default 30).
  - `pub fn build_router(state: AppState) -> axum::router::Router` and `pub struct AppState { pub config: Config, pub pool: Option<sqlx::MySqlPool> }`.
  - `GET /healthz` → 200 JSON `{"status":"ok"}`.

- [ ] **Step 1: Write failing test**

`app.rs` test: build router with `AppState { config: Config::from_map(&HashMap) (defaults + overrides), pool: None }`, oneshot `GET /healthz`, assert status 200 and body contains `"ok"`. Config parsing is tested via the pure helper `Config::from_map(&HashMap<String,String>) -> Config` that `Config::from_env()` delegates to — no env mutation in tests. Assert `from_map` picks up `VOID_BIND` and falls back to defaults for missing keys.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p void-server`
Expected: FAIL.

- [ ] **Step 3: Implement config + health route**

Implement as specified. `main.rs`: load config, build router, `axum::serve` with tokio listener on `config.bind`, tracing-subscriber init. If `DATABASE_URL` present, connect pool (`sqlx::MySqlPool::connect_lazy`) and run migrations at startup (Task 4 fills the migrate call; for now log a warning if DB configured but pool creation fails — server must still start).

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p void-server`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/server
git commit -m "feat(server): env config, app factory, health endpoint"
```

### Task 4: MySQL schema, migrations, dev environment

**Files:**
- Create: `crates/server/migrations/2026-12-10_000001_init.sql`, `docker-compose.yml`, `.env.example`, `README.md`
- Test: gated integration test in `crates/server/tests/migrations.rs`

**Interfaces:**
- Consumes: `AppState.pool` from Task 3.
- Produces: schema tables `users`, `sessions`, `guilds`, `guild_memberships`, `channels`, `messages`, `read_states`; auto-migrate on startup via `sqlx::migrate!("./migrations")`.

Schema (exact columns — later tasks depend on these names):
- `users`: `id BIGINT AUTO_INCREMENT PK`, `username VARCHAR(32) UNIQUE NOT NULL` (stored lowercase), `password_hash VARCHAR(255) NOT NULL`, `avatar_url VARCHAR(500) NULL`, `created_at DATETIME DEFAULT CURRENT_TIMESTAMP`.
- `sessions`: `token_hash CHAR(64) PK` (SHA-256 hex of token), `user_id BIGINT NOT NULL` (FK users), `expires_at DATETIME NOT NULL`, `created_at DATETIME DEFAULT CURRENT_TIMESTAMP`. Index on `user_id`, `expires_at`.
- `guilds`: `id BIGINT AUTO_INCREMENT PK`, `name VARCHAR(100) NOT NULL`, `owner_id BIGINT NOT NULL`, `created_at DATETIME DEFAULT CURRENT_TIMESTAMP`.
- `guild_memberships`: `guild_id BIGINT`, `user_id BIGINT`, composite PK, FKs cascade.
- `channels`: `id BIGINT AUTO_INCREMENT PK`, `guild_id BIGINT NOT NULL` FK, `name VARCHAR(100) NOT NULL`, `kind VARCHAR(20) NOT NULL DEFAULT 'text'` (`text`|`voice`), position/order columns optional.
- `messages`: `id BIGINT AUTO_INCREMENT PK`, `channel_id BIGINT NOT NULL` FK, `author_id BIGINT NOT NULL` FK, `content VARCHAR(4000) NOT NULL`, `client_msg_id VARCHAR(36) NULL`, `created_at DATETIME(3) DEFAULT CURRENT_TIMESTAMP(3)`, `edited_at DATETIME NULL`, `deleted TINYINT NOT NULL DEFAULT 0`. Index `(channel_id, id)`; `UNIQUE (channel_id, client_msg_id)` when not null is NOT expressible in MySQL — enforce dedupe in code instead; `FULLTEXT KEY ft_content (content)`.
- `read_states`: `user_id BIGINT`, `channel_id BIGINT`, `last_read_message_id BIGINT NOT NULL DEFAULT 0`, composite PK `(user_id, channel_id)`.

- [ ] **Step 1: Write the gated migration test**

`crates/server/tests/migrations.rs`: `#[tokio::test] async fn migrations_apply_cleanly()` — reads `VOID_TEST_DATABASE_URL`; if unset, `eprintln!("SKIP: VOID_TEST_DATABASE_URL unset")` and return; else connect to a scratch database, run `sqlx::migrate!("./migrations").run(&pool)`, assert no error, then query `information_schema.tables` for all seven tables.

- [ ] **Step 2: Run to verify it skips/fails appropriately**

Run: `cargo test -p void-server --test migrations`
Expected: SKIP notice, pass. With `VOID_TEST_DATABASE_URL` set against local docker MySQL: applies cleanly.

- [ ] **Step 3: Write the migration SQL + dev environment files**

Author `2026-12-10_000001_init.sql` with exactly the schema above. `docker-compose.yml`: service `mysql` using `mysql:8.4`, env root password `voiddev` (documented as dev-only), port `3306:3306`, healthcheck `mysqladmin ping`, volume for data. `.env.example`: `DATABASE_URL=mysql://void:void@localhost:3306/void`, `VOID_TEST_DATABASE_URL=` same shape, commented. `README.md`: prerequisites (Rust stable, Docker optional), `docker compose up -d`, create database `void`, run server, run client — exact commands.

- [ ] **Step 4: Verify migrations apply on a fresh DB**

Run (with local Docker daemon up): `docker compose up -d mysql`, create user/db per README, then `cargo test -p void-server --test migrations` with `VOID_TEST_DATABASE_URL` set.
Expected: PASS. If Docker can't start on this machine, record the blocker and rely on CI's service container.

- [ ] **Step 5: Wire auto-migrate into startup and commit**

In `main.rs`, when pool exists: `sqlx::migrate!("./migrations").run(&pool).await?` before serving; log failure and exit(1) if migrations fail when DB is configured.

```bash
git add crates/server docker-compose.yml .env.example README.md
git commit -m "feat(server): initial MySQL schema, auto-migrate on boot, dev compose stack"
```

### Task 5: Auth — register, login, logout, rate limiting

**Files:**
- Create: `crates/server/src/auth.rs`, `crates/server/src/ratelimit.rs`, `crates/server/tests/auth_flow.rs`
- Modify: `crates/server/src/app.rs` (routes), `crates/server/src/main.rs`

**Interfaces:**
- Consumes: `AppState.pool`, migration tables `users`/`sessions`.
- Produces:
  - `pub fn hash_password(p: &str) -> String` (argon2id, PHC string), `pub fn verify_password(hash: &str, p: &str) -> bool`.
  - `pub fn new_session_token() -> (String token, String token_hash)` — 32 random bytes hex; hash = SHA-256 hex of token.
  - `pub async fn create_user(pool, username, password) -> Result<UserPublic, AuthError>`; `AuthError::{InvalidUsername(&'static str), InvalidPassword(&'static str), UsernameTaken, BadRequest}` with `IntoResponse` mapping to 400/409.
  - `pub async fn login(pool, username, password) -> Result<(String /*token*/, UserPublic), AuthError>` — 401 on bad credentials (same error for unknown user and wrong password).
  - `pub struct RateLimiter { max: u32, window: Duration }` with `pub fn check(&self, key: &str, now: Instant) -> bool` — fixed-window counter, thread-safe (`Mutex<HashMap<String,(u32, Instant)>>`).
  - Routes: `POST /api/register`, `POST /api/login` → `{token, user}`, `POST /api/logout` (Bearer token header), each login attempt counted against the limiter keyed by IP+username.

- [ ] **Step 1: Write failing pure tests**

In `ratelimit.rs`: fixed window allows `max` checks then denies within window; allows again after window elapses (use injected `Instant`/clock param or `tokio::time::pause`); different keys independent. In `auth.rs`: `hash_password` output starts with `$argon2id$`; verify succeeds/fails correctly; username validation accepts `john_doe.1`, rejects `a`, `A` uppercase input is normalized to lowercase not rejected (store lowercase), rejects spaces/emoji/>32 chars; password < 8 chars rejected.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p void-server`
Expected: FAIL.

- [ ] **Step 3: Implement auth + limiter + routes**

Implement per signatures. sqlx query macros for all DB access. Register: validate → hash → insert (map MySQL duplicate-key error 1062 to `UsernameTaken`) → auto-login (return token). Login: fetch user by lowercase username, verify in constant time via argon2 verify, create session row, return token. Logout: delete session row by token hash. Wire limiter into login/register handlers using a shared `RateLimiter` in `AppState`.

- [ ] **Step 4: Write and run gated end-to-end auth tests**

`tests/auth_flow.rs` (skip pattern as Task 4): register unique username → 200 + token; register same username again → 409; login wrong password → 401; login correct → token that `logout` invalidates (subsequent authenticated call with it fails); username `evil'; DROP TABLE users;--` registers safely and `users` table still exists.

- [ ] **Step 5: Verify and commit**

Run: `cargo test -p void-server` — pure tests PASS everywhere; gated tests PASS with local DB or SKIP without.

```bash
git add crates/server
git commit -m "feat(server): argon2id auth, session tokens, rate limiting"
```

### Task 6: WebSocket gateway + chat persistence

**Files:**
- Create: `crates/server/src/ws.rs`, `crates/server/tests/ws_chat.rs`
- Modify: `crates/server/src/app.rs`, `crates/server/src/main.rs`, `crates/shared/src/messages.rs` (add `Ready` payload use)

**Interfaces:**
- Consumes: session tokens from Task 5; protocol types from Task 2.
- Produces:
  - `GET/upgrade /ws?token=<session>` — validates token against `sessions` (rejects expired), then upgrades.
  - On WS connect (token validated against `sessions`, expired rejected): server sends `Ready { user, guilds }` with the user's guilds/channels. Guild creation UI is out of scope: on first login a system-created "Welcome" guild with one text + one voice channel is auto-created (`pub async fn ensure_default_guild(pool, user_id) -> GuildInfo` in `auth.rs`).
  - Inbound `SendMessage`: validate length ≤ 4000, persist via `INSERT INTO messages (channel_id, author_id, content, client_msg_id)`, then broadcast `Message { id, .. , client_msg_id }` to all connections subscribed to that channel (membership-checked), and send `MessageAck { client_msg_id }` to the sender only.
  - Inbound `Read { channel_id, last_read_message_id }`: upsert the row in `read_states` for that user/channel. New route `GET /api/unread` (Bearer token) → JSON map `{ "<channel_id>": <count> }` where count = messages in that channel with `id > last_read_message_id` and `author_id != requester`.
  - Inbound `Typing { channel_id }`: relay `Typing { user_id, channel_id }` to other members of that channel (no persistence).
  - Inbound `Ping` → reply `Pong`. Outbound heartbeat task per connection: send `Ping` every `HEARTBEAT_INTERVAL_SECS`; close connection if no inbound traffic for 3× interval.
  - Abuse handling: frame size cap 64 KiB; invalid JSON/UTF-8 or unknown `type` → send `Error{code:"BAD_MESSAGE"}`, close that connection only; any handler error must never panic the process (wrap per-connection logic; tokio task JoinHandle errors logged).

- [ ] **Step 1: Write failing gated e2e test**

`tests/ws_chat.rs` (skip pattern as before): start server in-process on an ephemeral port with test DB pool (helper `spawn_test_server() -> (String base_url, JoinHandle)`); two users register+login over HTTP, connect two WS clients with tokens; user A sends `SendMessage` with `client_msg_id`; assert both receive `Message` with same content and A receives `MessageAck`; assert row exists in `messages`; assert B's `GET /api/unread` shows count ≥ 1 for the channel, then B sends `Read { channel_id, last_read_message_id }` and `/api/unread` returns 0 for it; assert oversized garbage frame closes only that socket while A/B stay connected; assert protocol version mismatch (`{"v":999,...}`) gets `Error{code:"PROTOCOL_VERSION"}`.

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p void-server --test ws_chat`
Expected: FAIL/SKIP-with-error until implemented.

- [ ] **Step 3: Implement the gateway**

Implement per interfaces. Connection registry: `Arc<Mutex<HashMap<i64 /*user_id*/, Vec<tokio::sync::broadcast::Sender<ServerMessage>>>>>` plus per-channel fanout via one broadcast per channel created lazily in a `DashMap`/`Mutex<HashMap<i64, broadcast::Sender>>` in `AppState`. Heartbeat via `tokio::time::interval` + `futures::StreamExt::timeout` on inbound. Use `tokio_tungstenite` (via axum's WebSocket upgrade) for both server side and tests.

- [ ] **Step 4: Verify heartbeat constant is honored**

Add a unit test with `tokio::time::pause`: drive the heartbeat scheduler fake-forward 75 s, assert ≥2 pings emitted and connection still open; at 100 s of silence assert close initiated.

- [ ] **Step 5: Commit**

```bash
git add crates/server crates/shared
git commit -m "feat(server): websocket gateway with chat persistence, heartbeats, abuse guards"
```

### Task 7: Client shell — login, live messages, dark theme

**Files:**
- Create: `crates/client/src/app.rs`, `crates/client/src/theme.rs`, `crates/client/src/net.rs`, `crates/client/src/main.rs` (modify)
- Test: inline `#[cfg(test)]` in `app.rs`

**Interfaces:**
- Consumes: `shared` protocol types; HTTP `/api/login`, `/api/register`; WS `/ws?token=`.
- Produces:
  - `pub enum Screen { Login(LoginModel), Main(MainModel) }`, `pub struct App { pub screen: Screen, pub status: Option<String> }`.
  - `pub enum Msg { UsernameChanged(String), PasswordChanged(String), ChannelSelected(i64), SubmitLogin, SubmitRegister, LoggedIn { token: String, user: UserPublic }, LoginFailed(String), Ready(UserPublic, Vec<GuildInfo>), Incoming(ServerMessage), UnreadCounts(std::collections::HashMap<i64, u32>), ComposerSubmitted(String), WsGone(String) }`.
  - `pub fn update(app: &mut App, msg: Msg) -> Option<Effect>` — pure state machine, no I/O. `Effect` = `{ HttpLogin { username, password }, HttpRegister { username, password }, WsConnect { token }, WsSend(ClientMessage), HttpUnread }`; the runtime (net.rs/main.rs) performs effects and feeds results back in as Msgs.
  - `pub fn should_notify(msg: &ServerMessage, active_channel_id: Option<i64>, window_focused: bool) -> bool` — true only for a `Message` that is not in the active channel, or in any channel while the window is unfocused; all other variants false. Pure; the runtime fires the OS notification via notify-rust when true.
  - `net.rs`: `pub async fn run(effect_rx, msg_tx)` bridging tokio tasks (reqwest calls, tungstenite WS reader/writer with automatic reconnect + exponential backoff capped at 30 s) into iced via `iced::subscription::channel`.

- [ ] **Step 1: Write failing state-machine tests**

In `app.rs`: (a) start on `Screen::Login`, `SubmitLogin` produces `Effect::HttpLogin` with trimmed username/password; (b) `LoggedIn` → screen becomes `Main` holding token+user, and produces `Effect::WsConnect`; (c) `Ready(guilds)` populates the channel list model; (d) `Incoming(ServerMessage::Message{..})` for the current channel appends exactly once per `client_msg_id` (duplicate ignored); (e) `LoginFailed("bad password")` sets `status` shown in UI; (f) empty username/password never produces an Effect; (g) `ChannelSelected(id)` produces `Effect::WsSend(ClientMessage::Read{channel_id: id, ..})` and clears that channel's badge from `UnreadCounts`; (h) `should_notify`: message in active channel while focused → false; message in non-active channel while focused → true; any message while unfocused → true; `Typing`/`Pong`/`Error` variants → always false.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p void-client`
Expected: FAIL.

- [ ] **Step 3: Implement update logic + theme**

Implement the pure state machine and `theme.rs` (dark palette: near-black backgrounds `#1e1f22`-family, blurple accent kept subtle — this is The Void's own identity, not a Discord clone; consistent 8px spacing grid). No I/O in these files.

- [ ] **Step 4: Wire the GUI + net bridge**

`main.rs`: iced `Application` for `App`; `net.rs` implements the bridge (HTTP via reqwest, WS via tokio-tungstenite with reconnect/backoff, heartbeat answered client-side). Login screen: username/password fields, login + register buttons, error text. Main screen: guild rail (names), channel list with unread badge counts fed by `UnreadCounts` (fetch via `Effect::HttpUnread` on WS connect and whenever a `Message` arrives for a non-active channel), message pane (scrollable, newest bottom, virtualized via iced's built-in `scrollable` with lazy rendering where available), composer text input sending `SendMessage` with uuid v4 `client_msg_id`. OS notifications fired through notify-rust exactly when `should_notify` returns true. Server URL configurable via env `VOID_SERVER_URL` (default `http://localhost:8790`, ws:// derived).

- [ ] **Step 5: Smoke-test manually and commit**

Run server locally (`cargo run -p void-server`) then client (`cargo run -p void-client`). Checklist: window opens titled "The Void"; register a user; main screen shows after login; send a message from two client instances (or one instance + curl wscat equivalent) and see it appear live; kill/restart server → client reconnects automatically. Then:

```bash
git add crates/client
git commit -m "feat(client): iced shell with login, live chat, dark theme, reconnecting net bridge"
```

### Task 8: Packaging + release pipeline

**Files:**
- Create: `dist.toml`, `.github/workflows/release.yml`, `crates/server/deploy/void-server.service`, `crates/server/deploy/nginx-vhost.conf.example`, `crates/server/deploy/coturn.example.conf`, `scripts/backup-mysql.sh`
- Modify: `README.md`

**Interfaces:**
- Consumes: workspace builds from Tasks 1–7.
- Produces: tag-triggered GitHub Release artifacts for Windows (msi via cargo-dist/wix or nsis), macOS (dmg, universal), Linux (appimage + deb); deploy config templates for the VPS.

- [ ] **Step 1: Add cargo-dist config**

`dist.toml`: per-system installers, `installation-mode = "one-click"` acceptable; macOS signing disabled (no budget — document Gatekeeper workaround in README: right-click → Open, or `xattr -dr com.apple.quarantine`). Verify locally: `cargo build --release --workspace` succeeds (full `cargo dist` artifact build validated on first tagged CI run, not required locally).

- [ ] **Step 2: Add release workflow**

`.github/workflows/release.yml`: on tag `v*` — cargo-dist action producing the three-platform artifacts attached to a GitHub Release. Unsigned artifacts are expected; README documents the friction and the workaround.

- [ ] **Step 3: Add deploy templates**

`void-server.service`: systemd unit with `MemoryMax=512M`, `Restart=always`, `EnvironmentFile=/etc/void/server.env`. `nginx-vhost.conf.example`: server_name `void.devcrafthouse.com`, proxy to 127.0.0.1:8790 with WebSocket upgrade headers, plus commented note that coturn gets a separate grey-cloud DNS record (CF free does not proxy UDP). `coturn.example.conf`: relay ports 49152–49999, use-auth-secret, static-auth-secret placeholder, no-tcp-relay off. `scripts/backup-mysql.sh`: mysqldump + gzip + 14-day retention, intended for cron.

- [ ] **Step 4: Commit**

```bash
git add dist.toml .github crates/server/deploy scripts README.md
git commit -m "chore: packaging pipeline and VPS deploy templates"
```

### Task 9: Push to GitHub

**Files:** none (remote operations).

- [ ] **Step 1: Create the repository** via GitHub MCP tool `create_repository` — name `the-void`, private (colleagues added explicitly; owner can flip to public later), no auto-init (history exists locally).
- [ ] **Step 2: Add remote and push** — `git remote add origin https://github.com/<owner>/the-void.git && git push -u main`. If credentials are rejected, stop and ask the owner to authenticate (Git Credential Manager prompt or PAT) — do not work around.
- [ ] **Step 3: Report** the repo URL to the owner and ask which colleague GitHub usernames should be added as collaborators (via MCP `add_collab` or owner does it in settings). *(Done 2026-12-10: pushed to pre-existing origin Banehub/wj-void; collaborator usernames still pending from owner.)*

### Task 10: Update & deploy pipeline

Owner requirement (2026-12-10): pushing to a specific branch updates the app on the VPS, and clients show an "update ready" popup/button. Design: spec section "Updates & deployment".

**Files:**
- Create: `deploy/void-deploy.sh`, `deploy/void-deploy.service`, `deploy/void-deploy.timer`, `crates/server/src/version.rs`, `crates/server/tests/version_endpoint.rs`, `crates/client/src/update.rs`, `docs/deploy.md`
- Modify: `crates/server/src/app.rs` (route), `crates/server/src/main.rs` (env), `crates/client/src/main.rs` + `app.rs` (check + dialog)

**Interfaces:**
- Consumes: workspace version (`Cargo.toml [workspace.package].version`), systemd on the VPS, SSH deploy key for GitHub read access.
- Produces:
  - `pub struct ReleaseInfo { pub client_version: Option<String>, pub download_url: Option<String> }` with `pub fn parse_release_info(raw: &str) -> Result<ReleaseInfo, String>` (tolerant: missing file → all None; malformed JSON → None fields, logged).
  - Route `GET /api/version` → `Json<ReleaseInfo>`, read from path in env `VOID_RELEASE_INFO` (default `/opt/void/release-info.json`; absent file → nulls, never an error).
  - `pub fn update_needed(current: &str, latest: &str) -> bool` — semver compare (add `semver` crate to client); client fetches `/api/version` at startup and hourly; when newer, `Msg::UpdateAvailable { version, download_url }` renders a dialog with an "Update ready" button that opens the URL via the `open` crate.
  - `deploy/void-deploy.sh`: flock-guarded; `git fetch origin deploy`; compares `origin/deploy` SHA vs recorded deployed SHA (`/opt/void/deployed-sha`); on difference: checkout, `cargo build --release` under `nice -n 10`, copy binary to `/opt/void/void-server.new`, stop service, swap, start, poll `/healthz` for 30 s, restore previous binary + restart on failure, write new deployed-sha and release-info.json. Systemd units run it every 2 min (`OnUnitActiveSec=2min`, `Type=oneshot`).

- [ ] **Step 1: Write failing tests** — server: `parse_release_info` on valid JSON, malformed JSON, empty string; `/api/version` returns nulls when file absent and values when present (point `VOID_RELEASE_INFO` at a temp file). Client: `update_needed("0.1.0","0.2.0") == true`, `("0.2.0","0.1.0") == false`, equal → false.

- [ ] **Step 2: Run tests to verify they fail** — `cargo test --workspace`.

- [ ] **Step 3: Implement** version.rs + route + client update.rs per signatures above; add `semver` and `open` deps to client crate.

- [ ] **Step 4: Verify** — `cargo test --workspace` green; clippy clean.

- [ ] **Step 5: Write deploy assets + docs** — the script and systemd units exactly as specified; `docs/deploy.md` covers one-time VPS setup: install rustup, generate SSH keypair, owner adds public key as repo deploy key, copy units, enable timer. Deploying to the VPS itself is a separate owner-approved step, not part of this task.

- [ ] **Step 6: Commit** — `git add deploy crates docs && git commit -m "feat: branch-triggered VPS deploys and client update notifications"`.

---

## Out of scope for this plan (separate plans follow)

- Phase-0 WebRTC spike (str0m vs webrtc over real NATs through coturn; iced video texture validation; RAM measurement) — its own throwaway plan.
- Voice channels, screenshare, video tiles (phases 2–3).
- Roles/permissions, invite codes, moderation, auto-update (phase 4).
- Actual VPS deployment runbook execution (templates land here; deploying is a follow-up once DNS/CF records exist).