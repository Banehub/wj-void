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

# The mysql:// client tools don't parse URIs (that's a driver-side feature),
# so split the URL into connection flags here.
url="${DATABASE_URL#mysql://}"
userinfo="${url%%@*}"
rest="${url#*@}"
hostport="${rest%%/*}"
dbname="${rest#*/}"
dbname="${dbname%%\?*}"
dbuser="${userinfo%%:*}"
dbpass="${userinfo#*:}"
dbhost="${hostport%%:*}"
dbport=""
if [ "$dbhost" != "$hostport" ]; then dbport="${hostport##*:}"; fi

dump_args=(--single-transaction --routines --events --host="$dbhost" --user="$dbuser")
[ -n "$dbport" ] && dump_args+=(--port="$dbport")
# MYSQL_PWD keeps the password out of the process list (and silences the
# "password on command line" warning); still not secret against root, but
# strictly better than argv for a nightly cron.
if [ -n "$dbpass" ]; then export MYSQL_PWD="$dbpass"; fi

# --single-transaction: consistent snapshot without locking chat tables.
mysqldump "${dump_args[@]}" "$dbname" | gzip -9 > "$out"

size="$(du -h "$out" | cut -f1)"
echo "[$(date -u +%FT%TZ)] backup ok: $out ($size)"

# Retention: drop anything older than RETENTION_DAYS.
find "$BACKUP_DIR" -name 'void-*.sql.gz' -mtime +"$RETENTION_DAYS" -delete