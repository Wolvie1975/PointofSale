# Healing Hideaway Kiosk — Fedora Deployment Guide

Step-by-step instructions for deploying the **Healing Hideaway Kiosk** (connected to SQL Server 2025) onto the dedicated **Fedora** kiosk machine.

> **Production rule:** Release builds **never** fall back to an in-memory store. If `DATABASE_URL` is missing or SQL Server is unreachable, the kiosk displays `"Can't connect right now"` and disables booking/checkout.

---

## 1. Prerequisites on the Fedora Machine

### Enable SSH before locking down the console
Once `kiosk.service` is enabled, `cage` runs without `-s`, so local VT switching (`Ctrl+Alt+F2–F6`) is disabled. Verify SSH access first:

```bash
sudo systemctl enable --now sshd
ip -4 addr
```

From another computer, confirm `ssh <user>@<ip>` works before proceeding.

### Install SQL Server's TLS certificate (recommended for production)
In production, omit `TrustServerCertificate=true` from `DATABASE_URL` and trust your SQL Server's CA/self-signed certificate in Fedora's system trust store (`rustls-native-certs` reads `/etc/pki/tls/certs/`):

```bash
sudo cp <sql-server-cert>.crt /etc/pki/ca-trust/source/anchors/
sudo update-ca-trust extract
```

Verify network reachability to SQL Server on port `1433`:

```bash
nc -zv <sql-server-ip> 1433
```

---

## 2. Build the `.rpm` Package (on a Fedora build machine)

1. Bump the version in `kiosk/package.json` (and `kiosk/src-tauri/Cargo.toml` if desired) so `dnf` treats the new `.rpm` as an upgrade.
2. Build the kiosk `.rpm`:

```bash
cd kiosk
npm ci
npm run release:kiosk
```

This builds with `src-tauri/tauri.kiosk.conf.json` (full-screen `1920x1080`, no window chrome) and copies the package to `releases/healing-hideaway-kiosk-<version>-1.x86_64.rpm`.

---

## 3. Install or Upgrade on the Fedora Kiosk

Copy the `.rpm` and `kiosk/deploy/kiosk.service` to the Fedora machine (or pull the repo there), then install:

```bash
# First install
sudo dnf install ./releases/healing-hideaway-kiosk-<version>-1.x86_64.rpm

# Upgrading an existing version (or reinstalling the same version)
sudo dnf upgrade ./releases/healing-hideaway-kiosk-<version>-1.x86_64.rpm
```

This installs `/usr/bin/healing-hideaway-kiosk` and pulls in `cage`, GTK, and WebKit.

---

## 4. Configure `systemd` and Environment Variables

### Create the `kiosk` user and install `kiosk.service`

```bash
sudo useradd -m kiosk
sudo cp kiosk/deploy/kiosk.service /etc/systemd/system/kiosk.service
```

### Add the root-only environment override (`DATABASE_URL`, `HH_STAFF_PIN`, `HH_WEBSITE_URL`)
Store all secrets in `/etc/systemd/system/kiosk.service.d/env.conf` with `0600` permissions so only `root` can read them:

```bash
sudo mkdir -p /etc/systemd/system/kiosk.service.d
sudo tee /etc/systemd/system/kiosk.service.d/env.conf >/dev/null <<'EOF'
[Service]
Environment="DATABASE_URL=Server=<sql-server-ip>,1433;Database=healing_hideaway;User Id=pos_kiosk;Password=<kiosk-password>;Encrypt=true"
Environment="HH_STAFF_PIN=<4-to-8-digit-pin>"
Environment="HH_WEBSITE_URL=https://<your-website-domain>"
EOF
sudo chmod 600 /etc/systemd/system/kiosk.service.d/env.conf
```

> **Note:** Do not put a space between `<sql-server-ip>,` and `1433`. If you are testing against a self-signed cert without adding it to `ca-trust`, append `;TrustServerCertificate=true` to `DATABASE_URL`.

### Enable boot-to-kiosk

```bash
sudo systemctl daemon-reload
sudo systemctl disable gdm
sudo systemctl enable --now kiosk.service
```

Reboot to confirm the machine boots straight into the Healing Hideaway kiosk:

```bash
sudo reboot
```

---

## 5. Verification & Troubleshooting

### Check service status and logs (via SSH)

```bash
sudo systemctl status kiosk.service
sudo journalctl -u kiosk.service -n 100 --no-pager
```

### Common issues
- **App shows `"Can't connect right now"`:**
  - Check `journalctl -u kiosk.service` for `[mssql]` connection or TLS errors.
  - Confirm `pos_kiosk` login and `hh_app` role membership exist on the target database (`healing_hideaway` or `healing_hideaway_dev`).
  - Confirm port `1433` is reachable from the Fedora machine (`nc -zv <sql-server-ip> 1433`).
- **Blank white/black screen on Wayland/WebKit:**
  - `kiosk/deploy/kiosk.service` already sets `Environment=WEBKIT_DISABLE_DMABUF_RENDERER=1`. If testing manually from a TTY, include it:
    ```bash
    WEBKIT_DISABLE_DMABUF_RENDERER=1 cage -s -- /usr/bin/healing-hideaway-kiosk
    ```
- **Maintenance / temporarily returning to desktop:**

```bash
sudo systemctl stop kiosk.service
sudo systemctl enable --now gdm
```
