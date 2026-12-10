#!/usr/bin/env bash
# Nightly MySQL backup for The Void: mysqldump + gzip, 14-day retention.
#
# Intended for cron on the VPS:
#   17 3 * * * /opt/void/scripts/backup-mysql.sh >> /var/log/void-backup.log 2>&1
#
# Env overrides:
#   DATABASE_URL   mysql://user:pass@host:port/db  (default below)
#   BACKUP_DIR     where dumps land                (default /var/backups/void)
#   RETENTION_DAYS how long to keep dumps          (default 14)

set -euo pipefail

DATABASE_URL="${DATABASE_URL:-mysql://root:CHANGEME@127.0.0.1:3306/void}"
BACKUP_DIR="${BACKUP_DIR:-/var/backups/void}"
RETENTION_DAYS="${RETENTION_DAYS:-14}"

mkdir -p "$BACKUP_DIR"

stamp="$(date -u +%Y%m%d-%H%M%S)"
out="$BACKUP_DIR/void-$stamp.sql.gz"

# --single-transaction: consistent snapshot without locking chat tables.
mysqldump --single-transaction --routines --events \
    "$DATABASE_URL" | gzip -9 > "$out"

size="$(du -h "$out" | cut -f1)"
echo "[$(date -u +%FT%TZ)] backup ok: $out ($size)"

# Retention: drop anything older than RETENTION_DAYS.
find "$BACKUP_DIR" -name 'void-*.sql.gz' -mtime +"$RETENTION_DAYS" -delete