#!/usr/bin/env bash
# Run as the normal VinylPi64 service user, never as root.
# systemd owns request cleanup; the worker survives the application restart.
set -Eeuo pipefail
umask 077
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
DIR="$ROOT/data/global/.web-update"
[[ "$(id -u)" != 0 ]] || { echo 'Refusing to run as root' >&2; exit 1; }
mapfile -t request < "$DIR/request"
[[ ${#request[@]} -eq 2 && "${request[0]}" =~ ^[a-f0-9]{32}$ && "${request[1]}" =~ ^[a-f0-9]{40}$ ]] \
  || { echo 'Invalid update request' >&2; exit 1; }
id="${request[0]}"
commit="${request[1]}"

write_state() {
  local status="$1" message="$2" tmp
  tmp="$(mktemp "$DIR/.state-XXXXXXXX")"
  # All interpolated values are either validated hex or fixed internal strings.
  printf '{"state":"%s","id":"%s","commit":"%s","message":"%s"}\n' \
    "$status" "$id" "$commit" "$message" > "$tmp"
  mv -f -- "$tmp" "$DIR/state.json"
}
finish() {
  local rc=$?
  trap - EXIT
  if (( rc == 0 )); then
    write_state succeeded 'Update installed and application restarted.'
  else
    write_state failed 'Update failed. Check the update service journal.'
  fi
  exit "$rc"
}
trap finish EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
write_state running 'Installing update. VinylPi64 will restart.'
export VINYLPI_WEB_UPDATE=1
export VINYLPI_EXPECTED_UPDATE_COMMIT="$commit"
export VINYLPI_UPDATE_DATA_DIR="$ROOT/data/global"
export VINYLPI_UPDATE_PORT=8080
export GIT_TERMINAL_PROMPT=0
export GIT_SSH_COMMAND='ssh -o BatchMode=yes'
bash "$ROOT/scripts/update.sh"
