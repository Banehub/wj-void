# The Void

A self-hosted Discord replacement built in Rust: native desktop clients (Windows, macOS, Linux) with text channels, and soon voice, video, and screenshare. Pure-Rust UI rendering — no Electron, no webview.

Design spec: `docs/superpowers/specs/2026-12-10-discord-replacement-design.md`
Implementation plan: `docs/superpowers/plans/2026-12-10-foundation.md`

## Workspace layout

| Crate | What it is |
|---|---|
| `crates/shared` | Versioned JSON protocol types shared by client and server |
| `crates/server` | axum + tokio backend: REST auth, WebSocket gateway, MySQL via sqlx |
| `crates/client` | iced desktop app |

## Prerequisites

- Rust stable (rustup)
- Docker (optional — only for a local dev MySQL)

## Local development

1. Start MySQL:

   ```sh
   docker compose up -d mysql
   docker compose exec mysql mysql -uroot -pvoiddev -e "CREATE DATABASE IF NOT EXISTS void_test;"
   ```

2. Configure env (copy `.env.example` to `.env` and adjust):

   ```sh
   copy .env.example .env   # Windows
   # cp .env.example .env   # macOS/Linux
   ```

3. Run the server (auto-applies migrations on boot):

   ```sh
   cargo run -p void-server
   ```

4. Run the client:

   ```sh
   cargo run -p void-client
   ```

## Tests

```sh
cargo test --workspace
```

Database-backed tests skip cleanly unless `VOID_TEST_DATABASE_URL` is set:

```sh
set VOID_TEST_DATABASE_URL=mysql://root:voiddev@localhost:3306/void_test   # Windows
# export VOID_TEST_DATABASE_URL=...                                          # Unix
cargo test --workspace
```

CI (GitHub Actions) runs fmt, clippy (`-D warnings`), and the full test suite against a MySQL 8 service container on both Ubuntu and Windows.

## Server configuration

Environment variables (see `.env.example`):

| Variable | Default | Meaning |
|---|---|---|
| `VOID_BIND` | `0.0.0.0:8790` | Listen address |
| `DATABASE_URL` | — | MySQL URL; server boots without it but DB routes fail |
| `SESSION_TTL_DAYS` | `30` | Session token lifetime |
| `RATE_LIMIT_MAX` | `30` | Login attempts per IP+username per 10 min |

## Releases

Pushing a tag like `v0.1.0` triggers `.github/workflows/release.yml`, which uses [cargo-dist](https://github.com/axodotdev/cargo-dist) to build and attach to a GitHub Release:

| Platform | Artifacts |
|---|---|
| Windows | MSI installer + `.zip` archive |
| macOS | `.tar.xz` archives (x86_64 + arm64) |
| Linux | `.tar.xz` archives (x86_64) |
| Any | `shell` / `powershell` install scripts, checksums, source tarball |

Both binaries ship: `void-client` (the desktop app) and `void-server` (grab the archive to deploy on the VPS without compiling).

**Artifacts are unsigned** (no code-signing budget). Expect friction and document the workarounds:

- **Windows:** SmartScreen will warn — "More info" → "Run anyway".
- **macOS:** Gatekeeper blocks first launch — right-click → Open, or `xattr -dr com.apple.quarantine /Applications/The\ Void.app`.
- **Linux:** run the binary from the extracted archive; no package-manager integration yet.

## Deployment notes

Templates live in `crates/server/deploy/`: `void-server.service` (systemd unit), `nginx-vhost.conf.example` (vhost for `void.devcrafthouse.com` with WebSocket upgrade headers), `coturn.example.conf` (voice relay, for the future voice task), `server.env.example`. Plus `scripts/backup-mysql.sh` (mysqldump + gzip, 14-day retention, cron-ready).

Note: Cloudflare's free proxy carries HTTP/WebSocket but not raw UDP — coturn needs its own DNS-only (grey-cloud) record.