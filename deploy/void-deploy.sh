#!/usr/bin/env bash
# Poll origin/deploy; when its SHA differs from the deployed one, rebuild
# void-server, swap it in behind a health check, and roll back on failure.
#
# Driven by void-deploy.timer (every 2 minutes). Runs as root on the VPS.
#
# Env overrides:
#   REPO_DIR            clone to watch          (default /opt/void/repo)
#   DEPLOYED_SHA_FILE   SHA memory              (default /opt/void/deployed-sha)
#   VOID_BIN            installed binary path   (default /opt/void/void-server)
#   VOID_SERVICE        systemd unit name       (default void-server)
#   HEALTHZ_URL         liveness probe          (default http://127.0.0.1:8790/healthz)
#   VOID_DOWNLOAD_URL   shown to clients in release-info.json
#                       (default GitHub latest release)

set -euo pipefail

REPO_DIR="${REPO_DIR:-/opt/void/repo}"
DEPLOYED_SHA_FILE="${DEPLOYED_SHA_FILE:-/opt/void/deployed-sha}"
VOID_BIN="${VOID_BIN:-/opt/void/void-server}"
VOID_SERVICE="${VOID_SERVICE:-void-server}"
HEALTHZ_URL="${HEALTHZ_URL:-http://127.0.0.1:8790/healthz}"
VOID_DOWNLOAD_URL="${VOID_DOWNLOAD_URL:-https://github.com/Banehub/wj-void/releases/latest}"
BRANCH="deploy"
LOCK_FILE="/run/lock/void-deploy.lock"

log() { echo "[$(date -u +%FT%TZ)] $*"; }

# Never overlap deploys: if a previous run is still going, exit quietly.
exec 9>"$LOCK_FILE"
flock -n 9 || { log "previous deploy still running; skipping"; exit 0; }

cd "$REPO_DIR"

git fetch origin "$BRANCH" --quiet
remote_sha="$(git rev-parse "origin/$BRANCH")"
deployed_sha="$(cat "$DEPLOYED_SHA_FILE" 2>/dev/null || echo none)"

if [ "$remote_sha" = "$deployed_sha" ]; then
    exit 0
fi
log "origin/$BRANCH changed: ${deployed_sha:0:7} -> ${remote_sha:0:7}; rebuilding"

# Force the local branch to exactly match the remote (deploy box discards
# any local edits on purpose).
git checkout --quiet -B "$BRANCH" "origin/$BRANCH"

nice -n 10 cargo build --release -p void-server
new_bin="$REPO_DIR/target/release/void-server"

# Stage the new binary next to the old one so rollback is a simple move.
cp "$new_bin" "${VOID_BIN}.new"
if [ -f "$VOID_BIN" ]; then
    cp "$VOID_BIN" "${VOID_BIN}.prev"
fi

rollback() {
    log "health check failed — rolling back"
    systemctl stop "$VOID_SERVICE" || true
    if [ -f "${VOID_BIN}.prev" ]; then
        mv "${VOID_BIN}.prev" "$VOID_BIN"
    fi
    systemctl start "$VOID_SERVICE" || true
}

mv "${VOID_BIN}.new" "$VOID_BIN"
systemctl restart "$VOID_SERVICE"

ok=false
for _ in $(seq 1 30); do
    sleep 1
    if curl -fsS "$HEALTHZ_URL" >/dev/null 2>&1; then
        ok=true
        break
    fi
done

if ! $ok; then
    rollback
    exit 1
fi

log "deploy verified healthy"
echo "$remote_sha" > "$DEPLOYED_SHA_FILE"

# Release info for clients: workspace version from the deployed commit plus
# the download URL. Written only after the health check passes, so clients
# are never told about a build that failed to come up.
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO_DIR/Cargo.toml" | head -n1)"
cat > /opt/void/release-info.json <<EOF
{"client_version": "${version}", "download_url": "${VOID_DOWNLOAD_URL}"}
EOF
log "release-info.json updated (v${version})"