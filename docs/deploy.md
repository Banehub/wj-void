# Deploying The Void to the VPS

> **Status 2026-12-10: provisioned and live.** The VPS (Cloud.co.za-Web,
> Ubuntu 24.04) runs the app at **https://void.devcrafthouse.com** behind
> Cloudflare (proxied A record → 169.239.182.194), TLS via certbot (auto-renews),
> MySQL database `void` with dedicated user (credentials in
> `/etc/void/server.env`, mode 600), nightly backups at 03:17 UTC via cron.
> The repo is **public**, so the box clones/fetches anonymously — no deploy
> keys or tokens are stored on it.

## For collaborators — how to deploy

That's it:

```sh
git push origin main:deploy    # or work directly on a deploy branch
```

Within ~2 minutes the VPS poller (`void-deploy.timer`) sees the new SHA,
rebuilds `void-server` in place, restarts the service, and polls
`/healthz` for up to 30 s. Healthy → done; unhealthy → automatic rollback
to the previous binary. No VPS credentials needed. Watch it happen with:

```sh
# on the VPS (owner access):
journalctl -u void-deploy.service -f        # deploy activity
cat /opt/void/deployed-sha                  # what's running
curl -s localhost:8790/healthz              # liveness
```

## For collaborators — how to cut a client release

One command from a clean checkout of `main`:

```powershell
.\scripts\release.ps1 patch     # or: minor, major, or an explicit 0.2.0
```

```sh
./scripts/release.sh patch      # macOS/Linux equivalent
```

It bumps the workspace version, commits, tags `v<X.Y.Z>`, and pushes
`main`, `main:deploy` (server redeploys within ~2 min → older clients then
show the "Update ready" banner) and the tag (GitHub builds MSI/zip/tar.xz
installers in ~5–15 min). The VPS mirrors every new release into
**https://void.devcrafthouse.com/downloads/** within ~5 min via
`release-sync.timer`, so friends never need a GitHub account — even once
the repo goes private (put a fine-grained PAT with *Contents: Read* in
`/etc/void/releases.env` as `GITHUB_TOKEN=...` on the box at that point).

---

One-time setup runbook (already executed on the production box; kept for
reference and re-provisioning). Templates live in `crates/server/deploy/`
(server/nginx/coturn) and `deploy/` (deploy poller). Nothing here executes
automatically from CI — deploys are driven by the VPS-side poller only.

## Layout on the box

```
/opt/void/
├── repo/                 # git clone, tracked on branch `deploy`
├── void-server           # installed binary (swapped by void-deploy.sh)
├── void-server.prev      # previous binary (rollback copy)
├── deployed-sha          # SHA currently considered deployed
├── release-info.json     # served at GET /api/version (written after healthy deploys)
└── scripts/void-deploy.sh
/etc/void/
├── server.env            # DATABASE_URL etc. for void-server.service
└── deploy.env            # optional: GIT_SSH_COMMAND, VOID_DOWNLOAD_URL
```

## One-time setup

1. **Toolchain + database**

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   # MySQL 8.4 via apt or Docker; create database `void` and a user with
   # privileges on it. Note the credentials for server.env.
   ```

2. **GitHub deploy key (read access)**

   ```sh
   ssh-keygen -t ed25519 -N "" -f /root/.ssh/void_deploy
   cat /root/.ssh/void_deploy.pub
   ```

   The owner adds that public key in GitHub → Settings → Collaborators →
   **Deploy keys**, tick "Allow read access" (the repo is
   `Banehub/wj-void`). Then tell git about it:

   ```sh
   mkdir -p /etc/void
   echo 'GIT_SSH_COMMAND=ssh -i /root/.ssh/void_deploy -o StrictHostKeyChecking=accept-new' \
       > /etc/void/deploy.env
   ```

3. **Clone + units**

   ```sh
   mkdir -p /opt/void/scripts
   git clone --branch main git@github.com:Banehub/wj-void.git /opt/void/repo
   cp crates/server/deploy/void-server.service /etc/systemd/system/
   cp crates/server/deploy/server.env.example /etc/void/server.env   # edit!
   cp deploy/void-deploy.sh /opt/void/scripts/ && chmod +x /opt/void/scripts/void-deploy.sh
   cp deploy/void-deploy.service deploy/void-deploy.timer /etc/systemd/system/
   systemctl daemon-reload
   ```

4. **Enable everything**

   ```sh
   systemctl enable --now void-server        # the app itself
   systemctl enable --now void-deploy.timer  # polls origin/deploy every 2 min
   ```

5. **Reverse proxy + backups** — see `crates/server/deploy/nginx-vhost.conf.example`
   (run `certbot --nginx -d void.devcrafthouse.com` afterwards) and schedule
   `scripts/backup-mysql.sh` nightly via cron.

## The deploy flow

1. Push commits to the **`deploy`** branch: `git push origin deploy`.
2. Within ~2 minutes `void-deploy.timer` fires; `void-deploy.sh` compares
   `origin/deploy`'s SHA against `/opt/void/deployed-sha` and, on a change:
   rebuilds (`nice -n 10 cargo build --release -p void-server`), stages the
   binary, restarts the service, and polls `/healthz` for up to 30 s.
3. Healthy → the new SHA is recorded and `release-info.json` is written with
   the workspace version + download URL. Unhealthy → the previous binary is
   restored and the service restarted automatically.
4. Clients poll `GET /api/version` at startup and hourly; when their version
   is older they show an "Update ready" banner with a Download button that
   opens the release page. (Notification-only in v1 — artifacts are unsigned,
   so users install the new build themselves.)

A `flock` guard prevents overlapping deploys if a build outlives the timer
interval.

## Notes

- Cloudflare's free tier proxies HTTP/WebSocket only — coturn (voice) needs a
  DNS-only record; see `crates/server/deploy/coturn.example.conf`.
- Client installers are served from our own domain: nginx exposes
  `/opt/void/downloads/` (an autoindex symlink) at
  `https://void.devcrafthouse.com/downloads/`, kept fresh by
  `release-sync.timer` → `/opt/void/scripts/release-sync.sh`.
  `VOID_DOWNLOAD_URL=https://void.devcrafthouse.com/downloads/` is set in
  `/etc/void/deploy.env`, so the banner's Download button points there.
  Until the first release is tagged, `/downloads/` 404s — that's expected.