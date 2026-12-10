#!/usr/bin/env bash
# Mirror the newest GitHub Release assets into /opt/void/downloads so friends
# can install/update without any GitHub account (private-repo release assets
# require auth; our own domain does not).
#
# Driven by release-sync.timer (every 5 minutes). Runs as root on the VPS.
#
# Env overrides (or put them in /etc/void/releases.env, sourced below):
#   REPO            GitHub repo to watch     (default Banehub/wj-void)
#   GITHUB_TOKEN    optional PAT; needed once the repo is private
#                   (fine-grained, Contents: Read, scoped to this repo)
#   RELEASES_DIR    where per-tag dirs live  (default /opt/void/releases)
#   DOWNLOADS_LINK  symlink nginx serves      (default /opt/void/downloads)
#   KEEP_TAGS       how many tag dirs to keep (default 2)

set -euo pipefail

if [ -f /etc/void/releases.env ]; then
    set -a
    # shellcheck disable=SC1091
    . /etc/void/releases.env
    set +a
fi

REPO="${REPO:-Banehub/wj-void}"
RELEASES_DIR="${RELEASES_DIR:-/opt/void/releases}"
DOWNLOADS_LINK="${DOWNLOADS_LINK:-/opt/void/downloads}"
KEEP_TAGS="${KEEP_TAGS:-2}"

auth_args=()
if [ -n "${GITHUB_TOKEN:-}" ]; then
    auth_args=(-H "Authorization: Bearer $GITHUB_TOKEN")
fi

log() { echo "[$(date -u +%FT%TZ)] $*"; }

exec 9>/run/lock/void-release-sync.lock
flock -n 9 || { log "previous sync still running; skipping"; exit 0; }

api="https://api.github.com/repos/$REPO/releases/latest"
meta="$(curl -fsS --max-time 20 "${auth_args[@]}" -H 'Accept: application/vnd.github+json' "$api" 2>/dev/null)" || {
    # 404 simply means no release has been tagged yet — not an error.
    log "no latest release reachable (404 or network); idle"
    exit 0
}

tag="$(printf '%s' "$meta" | sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' | head -n1)"
[ -n "$tag" ] || { log "could not parse tag_name from release API response"; exit 1; }

mkdir -p "$RELEASES_DIR"
current="$(readlink -f "$DOWNLOADS_LINK" 2>/dev/null || true)"
if [ "$current" = "$RELEASES_DIR/$tag" ]; then
    exit 0 # already mirrored
fi
log "new release $tag (currently serving $(basename "${current:-none}")); mirroring assets"

# Download every asset of the release into a staging dir, atomically per file.
dest="$RELEASES_DIR/$tag.new"
rm -rf "$dest"
mkdir -p "$dest"
assets="$(printf '%s' "$meta" | sed -n 's/.*"browser_download_url":[[:space:]]*"\([^"]*\)".*/\1/p')"
[ -n "$assets" ] || { log "release $tag has no assets"; rm -rf "$dest"; exit 1; }
while IFS= read -r url; do
    [ -n "$url" ] || continue
    name="$(basename "$url")"
    curl -fsSL --max-time 600 "${auth_args[@]}" -H 'Accept: application/octet-stream' \
        -o "$dest/$name.part" "$url"
    mv "$dest/$name.part" "$dest/$name"
    log "  got $name"
done <<< "$assets"

# Publish: rename staging out of .new, then flip the symlink atomically.
rm -rf "$RELEASES_DIR/$tag"
mv "$dest" "$RELEASES_DIR/$tag"
ln -s "$RELEASES_DIR/$tag" "$DOWNLOADS_LINK.tmp"
mv -Tf "$DOWNLOADS_LINK.tmp" "$DOWNLOADS_LINK"
log "downloads now serving $tag"

# Prune: keep the newest KEEP_TAGS tag dirs (mtime order ≈ release order),
# never the one currently served.
cd "$RELEASES_DIR"
active="$(readlink -f "$DOWNLOADS_LINK")"
ls -1dt */ 2>/dev/null | sed 's:/$::' | grep -v '\.new$' | tail -n "+$((KEEP_TAGS + 1))" |
    while IFS= read -r old; do
        target="$RELEASES_DIR/$old"
        if [ "$target" != "$active" ]; then
            rm -rf "$target"
            log "pruned $old"
        fi
    done
exit 0