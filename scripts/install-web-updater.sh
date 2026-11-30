#!/usr/bin/env bash
# One-time opt-in for browser updates on an existing standard systemd install.
# Run as the VinylPi64 service user (without sudo); only unit installation is privileged.
set -Eeuo pipefail
umask 077
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
DIR="$ROOT/data/global/.web-update"
USER_NAME="$(id -un)"
SERVICE=vinylpi64.service
fail() { echo "ERROR: $*" >&2; exit 1; }
[[ "$(uname -m)" == aarch64 ]] || fail 'Requires a 64-bit ARM64 Raspberry Pi'
[[ "$(id -u)" != 0 ]] || fail 'Run as the normal VinylPi64 user, not root'
[[ "$ROOT" =~ ^/[a-zA-Z0-9_./-]+$ && "$USER_NAME" =~ ^[a-zA-Z_][a-zA-Z0-9_-]*$ ]] \
  || fail 'Unsupported project path or username'
[[ -x "$ROOT/target/release/vinylpi64" && -d "$ROOT/data/global" ]] || fail 'Install VinylPi64 first'
[[ -x /usr/bin/systemctl ]] || fail 'Missing /usr/bin/systemctl'
[[ "$(systemctl show -p User --value "$SERVICE")" == "$USER_NAME" ]] \
  || fail 'Run as the user configured in vinylpi64.service'
[[ "$(systemctl show -p WorkingDirectory --value "$SERVICE")" == "$ROOT" ]] \
  || fail 'The systemd service uses a different project directory'
exec_start="$(systemctl show -p ExecStart --value "$SERVICE")"
[[ "$exec_start" == *"$ROOT/target/release/vinylpi64 --root $ROOT --data-dir $ROOT/data/global"* \
   && "$exec_start" == *'--port 8080 '* ]] \
  || fail 'This setup supports the standard service layout (data/global, port 8080) only'
systemctl is-active --quiet "$SERVICE" || fail 'Start vinylpi64.service first'
[[ ! -e "$DIR/request" ]] || fail 'An update request is still present; check vinylpi64-update.service first'
[[ ! -L "$DIR" ]] || fail 'Update state directory must not be a symbolic link'
mkdir -p "$DIR"
[[ -O "$DIR" ]] || fail 'Update state directory is not owned by the service user'
chmod 700 "$DIR"
if [[ ! -e "$DIR/token" ]]; then
  od -An -N32 -tx1 /dev/urandom | tr -d ' \n' > "$DIR/token"
  printf '\n' >> "$DIR/token"
fi
[[ -f "$DIR/token" && ! -L "$DIR/token" && -O "$DIR/token" ]] || fail 'Invalid token file'
[[ "$(cat "$DIR/token")" =~ ^[a-f0-9]{64}$ ]] || fail 'Invalid token contents'
chmod 600 "$DIR/token"

sudo -v
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT
# A user-owned script is never executed as root. The worker runs as this user;
# only starting and stopping the one root-owned systemd unit is delegated.
cat > "$stage/sudoers" <<RULE
$USER_NAME ALL=(root) NOPASSWD: /usr/bin/systemctl stop vinylpi64.service, /usr/bin/systemctl start vinylpi64.service
RULE
sudo visudo -cf "$stage/sudoers" >/dev/null
cat > "$stage/vinylpi64-update.service" <<UNIT
[Unit]
Description=VinylPi64 web update worker
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
User=$USER_NAME
WorkingDirectory=$ROOT
ExecStart=/bin/bash $ROOT/scripts/web-update-worker.sh
ExecStopPost=/usr/bin/rm -f $DIR/request
TimeoutStartSec=900
TimeoutStopSec=90
UMask=0077
UNIT
cat > "$stage/vinylpi64-update.path" <<UNIT
[Unit]
Description=Watch VinylPi64 web update requests

[Path]
PathExists=$DIR/request
Unit=vinylpi64-update.service

[Install]
WantedBy=multi-user.target
UNIT
sudo install -o root -g root -m 0440 "$stage/sudoers" /etc/sudoers.d/99-vinylpi64-update
sudo install -o root -g root -m 0644 "$stage/vinylpi64-update.service" /etc/systemd/system/vinylpi64-update.service
sudo install -o root -g root -m 0644 "$stage/vinylpi64-update.path" /etc/systemd/system/vinylpi64-update.path
sudo systemctl daemon-reload
sudo systemctl enable --now vinylpi64-update.path
printf '\nWeb updates enabled. Retrieve your private update token with:\n  cat %q\n' "$DIR/token"
echo 'Keep the token private. Enter it in About when installing an update.'
echo 'Use the update button only on a trusted network; HTTPS is recommended.'
