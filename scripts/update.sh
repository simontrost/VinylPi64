#!/usr/bin/env bash
# Pi Zero 2 W (64-bit): install the tested ARM64 build from master or a trusted branch.
# Run from the installed master checkout. Branch builds need authenticated gh.
# --branch feature/name|fix/name|refactor/name: temporary systemd override.
# --rollback: return to installed master offline. No arguments: update master.
set -Eeuo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$ROOT"
BRANCH=master
SERVICE=vinylpi64.service
BIN="$ROOT/target/release/vinylpi64"
DATA_DIR="${VINYLPI_UPDATE_DATA_DIR:-$ROOT/data/global}"
PORT="${VINYLPI_UPDATE_PORT:-8080}"

fail() { echo "ERROR: $*" >&2; exit 1; }
command -v git >/dev/null && command -v curl >/dev/null && command -v sha256sum >/dev/null && command -v tar >/dev/null || fail 'git, curl, sha256sum and tar are required'
[[ "$(uname -m)" == aarch64 ]] || fail 'Only the 64-bit ARM64 Pi is supported by this updater'
[[ "$(git symbolic-ref --quiet --short HEAD)" == "$BRANCH" ]] || fail "Checkout branch $BRANCH first"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || fail 'Tracked files are modified. Commit or stash them first'
[[ "$(git remote get-url origin)" =~ (^git@github\.com:|^https://github\.com/|^ssh://git@github\.com/)simontrost/VinylPi64(\.git)?$ ]] || fail 'The origin remote must point to simontrost/VinylPi64'

# Test deployments override only the running service until reboot.
dropin="/run/systemd/system/$SERVICE.d/90-vinylpi-test.conf"
slots="$ROOT/target/pi-tests"
repo=simontrost/VinylPi64
mode=master
case ${1:-} in
  --status)
    if [[ -f "$dropin" ]]; then
      head -n 1 "$dropin"
      active_bin=$(awk -F '[= ]' '/^ExecStart=\// {print $2}' "$dropin")
      if [[ -x "$active_bin" ]]; then "$active_bin" --version; fi
    else
      echo "master $(git rev-parse HEAD)"
      if [[ -x "$BIN" ]]; then "$BIN" --version; fi
    fi
    systemctl is-active "$SERVICE" || true
    exit 0 ;;
  --branch)
    [[ $# == 2 ]] || fail 'Usage: update.sh --branch feature/name|fix/name|refactor/name'
    branch=$2
    [[ "$branch" =~ ^(feature|fix|refactor)/.+ ]] && git check-ref-format "refs/heads/$branch" \
      || fail 'Expected a valid feature/, fix/ or refactor/ branch'
    mode=test ;;
  --rollback)
    [[ $# == 1 ]] || fail 'Usage: update.sh --rollback'
    mode=restore ;;
esac
if [[ "${VINYLPI_WEB_UPDATE:-}" == 1 ]]; then
  [[ "$mode" == master && ! -f "$dropin" ]] || fail 'Exit test mode via SSH first'
fi
before="$(git rev-parse HEAD)"

if [[ "$mode" == master && "${1:-}" != "--apply" ]]; then
  [[ $# -eq 0 ]] || fail 'Unexpected arguments'

  echo "Fetching $BRANCH..."
  git fetch --no-tags origin "$BRANCH"
  wanted="$(git rev-parse FETCH_HEAD)"
  [[ -z "${VINYLPI_EXPECTED_UPDATE_COMMIT:-}" || "$wanted" == "$VINYLPI_EXPECTED_UPDATE_COMMIT" ]] \
    || fail 'Master changed since the update check; check again'

  git merge-base --is-ancestor "$before" "$wanted" \
    || fail 'Remote is not a fast-forward'

  tmp_updater="$(mktemp "$ROOT/scripts/.update-XXXXXXXX")"
  trap 'rm -f "$tmp_updater"' EXIT

  git show "$wanted:scripts/update.sh" > "$tmp_updater"

  echo 'Using updater from requested commit...'
  bash "$tmp_updater" --apply "$wanted"
  exit $?
fi

if [[ "$mode" == master ]]; then
  [[ $# -eq 2 ]] || fail 'Missing target commit'
  wanted="$2"
  [[ "$wanted" =~ ^[a-f0-9]{40}$ ]] || fail 'Invalid target commit'
fi
command -v flock >/dev/null || fail 'flock is required'
exec 9>"$(git rev-parse --git-path vinylpi-update.lock)"
flock -n 9 || fail 'Another update is running'
before="$(git rev-parse HEAD)"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || fail 'Tracked files are modified. Commit or stash them first'
# The independent web worker is deliberately non-interactive. Its sudoers rule
# grants only these two exact systemctl operations; CLI behavior is unchanged.
service_ctl=(sudo /usr/bin/systemctl)
if [[ "${VINYLPI_WEB_UPDATE:-}" == 1 ]]; then
  service_ctl=(sudo -n /usr/bin/systemctl)
fi

if [[ -f "$dropin" || "$mode" != master ]]; then
  [[ "${VINYLPI_WEB_UPDATE:-}" != 1 ]] || fail 'Exit test mode via SSH first'
  [[ "$ROOT" =~ ^/[a-zA-Z0-9_./-]+$ && "$PORT" =~ ^[0-9]{1,5}$ ]] || fail 'Unsupported service path or port'
  [[ -x "$BIN" ]] || fail 'Install master first'
  if [[ "$mode" == test ]]; then
    systemctl is-active --quiet "$SERVICE" || fail 'A running vinylpi64.service is required'
  fi
  working=$(systemctl show "$SERVICE" -p WorkingDirectory --value)
  [[ "$working" == "$ROOT" || "$working" == "$slots/1/src" || "$working" == "$slots/2/src" ]] \
    || fail 'Service belongs to another installation'
  [[ "$(systemctl show "$SERVICE" -p User --value)" == "$(id -un)" ]] || fail 'Run as the service user'
fi
if [[ "$mode" == test ]]; then
  command -v gh >/dev/null || fail 'GitHub CLI required. Run gh auth login first.'
  git fetch --no-tags origin "refs/heads/$branch"
  wanted=$(git rev-parse --verify 'FETCH_HEAD^{commit}')
  echo "Testing $branch at $wanted"
elif [[ "$mode" == restore ]]; then
  [[ -f "$dropin" ]] || fail 'No test deployment active'
  wanted=$before
else
  [[ -z "${VINYLPI_EXPECTED_UPDATE_COMMIT:-}" || "$wanted" == "$VINYLPI_EXPECTED_UPDATE_COMMIT" ]] \
    || fail 'Unexpected target commit'

  git merge-base --is-ancestor "$before" "$wanted" || fail 'Remote is not a fast-forward; refusing to update'
  echo "Requested commit: $wanted"
  # Every commit uses its own immutable release filename. The rolling asset URL
  # previously served stale archives from GitHub/CDN caches after --clobber.
  version="$(git show "$wanted:Cargo.toml" | awk -F '"' '/^version = "/ {print $2; exit}')"
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'Invalid package version'
  tag="v${version}"
  echo "Requested version: v${version} (release $tag)"
  URL="https://github.com/simontrost/VinylPi64/releases/download/${tag}/vinylpi64-aarch64-${wanted}.tar.gz"
fi
stage="$(mktemp -d)"
updating=false
backup="$stage"
had_binary=false
new_binary_installed=false
seed=
switching=false
restore_unit() {
  if [[ -f "$stage/previous.conf" ]]; then
    sudo install -D -m 0644 "$stage/previous.conf" "$dropin" || return 1
  else
    sudo rm -f "$dropin" || return 1
  fi
  sudo /usr/bin/systemctl daemon-reload
}
rollback() {
  echo 'Update failed; restoring the previous binary and source checkout...' >&2
  if $was_running; then "${service_ctl[@]}" stop "$SERVICE" || true; fi
  if [[ -n "$backup" && -f "$backup/vinylpi64.previous" ]]; then
    install -m 755 "$backup/vinylpi64.previous" "$BIN.restore" && mv -f "$BIN.restore" "$BIN" || true
  elif $new_binary_installed && ! $had_binary; then
    rm -f "$BIN"
  fi
  if [[ "$mode" == master ]]; then git reset --hard "$before" || true; fi
  if $switching && ! restore_unit; then
    echo 'Could not restore the systemd override. Check the service before restarting.' >&2
    return 1
  fi
  if $was_running; then "${service_ctl[@]}" start "$SERVICE" || true; fi
  echo 'Database state is not automatically reverted.' >&2
}
cleanup() {
  result=$?
  trap - EXIT
  if (( result != 0 )) && $updating; then rollback; fi
  if [[ -n "${seed:-}" && "$seed" == "$ROOT/data/testing/.seed-"* ]]; then rm -rf "$seed"; fi
  rm -rf "$stage"
  exit "$result"
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT
if [[ "$mode" == test ]]; then
  # Match the exact workflow, repository, branch and SHA. Never install a PR run.
  run_id=$(gh api --method GET "repos/$repo/actions/workflows/tests.yml/runs" \
    -f branch="$branch" -f head_sha="$wanted" -f status=success \
    --jq '[.workflow_runs[] | select((.event == "push" or .event == "workflow_dispatch") and .head_repository.full_name == "simontrost/VinylPi64")] | .[0].id // empty') \
    || fail 'Cannot query Actions. Check gh auth status and Actions read access.'
  [[ "$run_id" =~ ^[0-9]+$ ]] || fail "No successful build for $wanted yet. Check GitHub Actions."
  gh run download "$run_id" -R "$repo" -n "vinylpi64-aarch64-$wanted" -D "$stage/download" \
    || fail 'Artifact unavailable. Re-run the workflow if it expired.'
  mv "$stage/download/vinylpi64-aarch64.tar.gz" "$stage/build.tar.gz"
elif [[ "$mode" == master ]]; then
  # 404 means GitHub Actions has not yet finished publishing this push.
  curl --fail --location --silent --show-error --retry 3 --retry-delay 2 \
    --connect-timeout 10 --max-time 120 \
    --output "$stage/build.tar.gz" "$URL" \
    || fail 'ARM64 release for this commit is not available; check the latest GitHub Actions run'
fi
if [[ "$mode" != restore ]]; then
  # Prevent an archive with unexpected entries or paths from being installed.
  contents="$(tar -tzf "$stage/build.tar.gz")" || fail 'Invalid release archive'
  expected="$(printf 'vinylpi64\ncommit.txt\nsha256.txt')"
  [[ "$contents" == "$expected" ]] || fail 'Unexpected contents in release archive'
  tar -xzf "$stage/build.tar.gz" -C "$stage" \
    vinylpi64 commit.txt sha256.txt
  [[ "$(cat "$stage/commit.txt")" == "$wanted" ]] || fail "Release archive commit does not match $wanted; refusing to install"
  [[ "$(cat "$stage/sha256.txt")" =~ ^[a-f0-9]{64}[[:space:]][[:space:]]vinylpi64$ ]] || fail 'Unexpected checksum manifest'
  (cd "$stage" && sha256sum --check --status sha256.txt) || fail 'Release checksum verification failed'
  chmod 755 "$stage/vinylpi64"
  "$stage/vinylpi64" --version >/dev/null || fail 'Downloaded ARM64 binary cannot run on this Pi'
fi
installed_service=false
was_running=false
if systemctl cat "$SERVICE" >/dev/null 2>&1; then
  installed_service=true
  if systemctl is-active --quiet "$SERVICE"; then
    was_running=true
  fi
fi
if ! $was_running && pgrep -u "$(id -u)" -x vinylpi64 >/dev/null; then
  fail 'A manually started VinylPi64 process is still running. Stop it with Ctrl+C first.'
fi

if [[ "${VINYLPI_WEB_UPDATE:-}" == 1 ]]; then
  $was_running || fail 'The VinylPi64 systemd service is not running'
  sudo -n -l /usr/bin/systemctl stop "$SERVICE" >/dev/null \
    && sudo -n -l /usr/bin/systemctl start "$SERVICE" >/dev/null \
    || fail 'Web updater service permissions are missing; rerun install-web-updater.sh'
elif $was_running; then
  sudo -v || fail 'sudo access is required to restart the VinylPi64 service'
fi

if [[ "$mode" == test ]] && ! $was_running; then fail 'Service stopped during download'; fi
if [[ -f "$dropin" ]]; then
  cp "$dropin" "$stage/previous.conf"
fi
if [[ "$mode" == test ]]; then
  # Alternate between two detached checkouts, preserving the active one on failure.
  slot=1
  if [[ -f "$dropin" ]] && grep -Fxq "WorkingDirectory=$slots/1/src" "$dropin"; then slot=2; fi
  dir="$slots/$slot"
  tree="$dir/src"
  mkdir -p "$dir"
  if [[ -d "$tree" ]]; then
    git worktree remove "$tree" || fail "Check local changes in $tree"
  fi
  git worktree add --detach "$tree" "$wanted"
  # dotenvy searches parents for vinylpi.env and .env in this nested checkout.
  install -m 755 "$stage/vinylpi64" "$dir/vinylpi64"
  key=$(printf '%s' "$branch" | sha256sum)
  test_data="$ROOT/data/testing/${key%% *}"
  [[ -d "$DATA_DIR" ]] || fail 'Missing master data directory'
  cat > "$stage/test.conf" <<EOF
# $branch $wanted
[Service]
WorkingDirectory=$tree
ExecStart=
ExecStart=$dir/vinylpi64 --root $tree --data-dir $test_data --bind 0.0.0.0 --port $PORT
EOF
elif [[ "$mode" == master ]]; then
  # Source and binary must have the same commit.
  # Only a temporary binary rollback copy is retained.
  mkdir -p "$(dirname "$BIN")"
  if [[ -f "$BIN" ]]; then
    had_binary=true
    cp -p "$BIN" "$backup/vinylpi64.previous"
  fi
fi
updating=true
if $was_running; then
  echo "Stopping $SERVICE for safe replacement..."
  "${service_ctl[@]}" stop "$SERVICE"
fi
if [[ "$mode" == test ]]; then
  # Copy SQLite and its sidecars only after the service has stopped.
  if [[ ! -d "$test_data" ]]; then
    mkdir -p -m 700 "$ROOT/data/testing"
    seed=$(mktemp -d "$ROOT/data/testing/.seed-XXXXXXXX")
    cp -aL "$DATA_DIR/." "$seed/"
    mv -T "$seed" "$test_data"
  fi
  echo "Test data: $test_data"
  switching=true
  sudo install -D -m 0644 "$stage/test.conf" "$dropin"
  sudo /usr/bin/systemctl daemon-reload
elif [[ -f "$dropin" ]]; then
  switching=true
  sudo rm -f "$dropin"
  sudo /usr/bin/systemctl daemon-reload
fi
if [[ "$mode" == master ]]; then
  echo 'Fast-forwarding source checkout...'
  git merge --ff-only "$wanted" || fail 'Git fast-forward failed; binary was not changed'
  install -m 755 "$stage/vinylpi64" "$BIN.new"
  mv -f "$BIN.new" "$BIN"
  new_binary_installed=true
fi
if $was_running; then
  echo "Starting $SERVICE..."
  "${service_ctl[@]}" start "$SERVICE" || fail 'New service failed to start'
  healthy=false
  for (( attempt=0; attempt<20; attempt++ )); do
    if ! systemctl is-active --quiet "$SERVICE"; then break; fi
    if curl --silent --fail --max-time 2 "http://127.0.0.1:${PORT}/api/health" | grep -q '"ok":true'; then
      healthy=true
      break
    fi
    sleep 1
  done
  $healthy || fail 'Updated service did not pass health check; see journalctl -u vinylpi64.service'
  echo "Updated and verified $SERVICE."
else
  echo 'Binary updated. No running VinylPi64 systemd service detected.'
  if $installed_service; then
    echo "Start when ready: sudo systemctl start $SERVICE"
  else
    echo "For manual testing: $BIN --root $ROOT --data-dir $DATA_DIR --port $PORT"
    echo 'Optional one-time auto-start: bash scripts/install-service.sh'
  fi
fi
updating=false
printf 'Installed commit: %s\n' "$wanted"
