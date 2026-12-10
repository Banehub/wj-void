#!/usr/bin/env bash
# One-command release for The Void (macOS/Linux counterpart of release.ps1).
#
# Usage:  ./scripts/release.sh <patch|minor|major|X.Y.Z>
# Example: ./scripts/release.sh 0.2.0
#
# Bumps the workspace version in Cargo.toml, commits, tags v<X.Y.Z>, pushes
# main, main:deploy (VPS auto-redeploys within ~2 min) and the tag (GitHub
# builds installer assets; the VPS mirrors them to
# https://void.devcrafthouse.com/downloads/ within ~5 min of the release
# appearing). Older clients then show the "Update ready" banner.
#
# Requirements: clean working tree, checked out on main, git credentials that
# can push to Banehub/wj-void.

set -euo pipefail
cd "$(dirname "$0")/.."

if [ $# -ne 1 ]; then
    echo "usage: $0 <patch|minor|major|X.Y.Z>" >&2
    exit 1
fi

[ -z "$(git status --porcelain)" ] || { echo "working tree is not clean — commit or stash first" >&2; exit 1; }
branch="$(git rev-parse --abbrev-ref HEAD)"
[ "$branch" = "main" ] || { echo "releases must be cut from main (currently on '$branch')" >&2; exit 1; }

current="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n1)"
[ -n "$current" ] || { echo "could not find a workspace version line in Cargo.toml" >&2; exit 1; }

case "$1" in
    patch) IFS=. read -r a b c <<< "$current"; new="$a.$b.$((c + 1))" ;;
    minor) IFS=. read -r a _b _ <<< "$current"; new="$a.$((_b + 1)).0" ;;
    major) IFS=. read -r a _b _ <<< "$current"; new="$((a + 1)).0.0" ;;
    *)     new="${1#v}" ;;
esac
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "'$1' is not patch/minor/major or a X.Y.Z version" >&2; exit 1; }

if git rev-parse -q --verify "refs/tags/v$new" >/dev/null; then
    echo "tag v$new already exists — pick another version" >&2
    exit 1
fi

sed -i.bak "s/^version = \"$current\"/version = \"$new\"/" Cargo.toml && rm -f Cargo.toml.bak

# Refresh Cargo.lock so the committed lock matches (best effort: a stale lock
# never breaks CI or release builds, they re-resolve).
cargo metadata --format-version 1 --offline >/dev/null 2>&1 || true

git add Cargo.toml
git status --porcelain | grep -q 'Cargo\.lock' && git add Cargo.lock
git commit -m "release v$new" >/dev/null
git tag "v$new"

git push origin main
git push origin main:deploy
git push origin "v$new"

echo ""
echo "Released v$new:"
echo "  - VPS server redeploys within ~2 min; clients then show the update banner"
echo "  - Installers build in ~5-15 min and appear at https://void.devcrafthouse.com/downloads/"