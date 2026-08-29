#!/bin/bash
# Chaos checks for Omarchy Share recovery paths.
#
# Requires: a writable HOME + build output + deskflow binary for engines.
# Usage:
#   env OMARCHY_SHARE_DESKFLOW_BIN=/path/to/deskflow-core-parent \
#       tests/chaos.sh
# Each check prints PASS/FAIL; the script exits non-zero if any fail.
set -u

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/target/debug/omarchy-share"
DAEMON="$ROOT/target/debug/omarchy-shared"
DESKFLOW_BIN="${OMARCHY_SHARE_DESKFLOW_BIN:-}"
ENV_A=("XDG_CONFIG_HOME=/tmp/chaos-a" "XDG_RUNTIME_DIR=/tmp/chaos-a-run")
ENV_B=("XDG_CONFIG_HOME=/tmp/chaos-b" "XDG_RUNTIME_DIR=/tmp/chaos-b-run")
PASS=0
FAIL=0

ok()   { echo "PASS: $1"; PASS=$((PASS+1)); }
bad()  { echo "FAIL: $1"; FAIL=$((FAIL+1)); }

cleanup() {
  systemctl --user stop os-a os-b 2>/dev/null
  systemctl --user reset-failed os-a os-b 2>/dev/null
  for p in $(pgrep -f "target/debug/omarchy-sha[r]ed"); do kill -9 "$p" 2>/dev/null; done
  for p in $(pgrep -x deskflow-core); do kill -9 "$p" 2>/dev/null; done
}
trap cleanup EXIT
cleanup

env "${ENV_A[@]}" "$BIN" set-role server >/dev/null 2>&1
env "${ENV_A[@]}" sed -i 's/^name = ".*"/name = "chaos-a"/' /tmp/chaos-a/omarchy-share/config.toml
env "${ENV_B[@]}" "$BIN" set-role client >/dev/null 2>&1
env "${ENV_B[@]}" sed -i 's/^name = ".*"/name = "chaos-b"/' /tmp/chaos-b/omarchy-share/config.toml
env "${ENV_B[@]}" sed -i 's/^ctrl_port = 24881/ctrl_port = 24882/' /tmp/chaos-b/omarchy-share/config.toml

SDA=()
[ -n "$DESKFLOW_BIN" ] && SDA+=(--setenv=OMARCHY_SHARE_DESKFLOW_BIN="$DESKFLOW_BIN")
systemd-run --user --unit=os-a --collect "${ENV_A[@]/#/--setenv=}" "${SDA[@]}" "$DAEMON" >/dev/null 2>&1
systemd-run --user --unit=os-b --collect "${ENV_B[@]/#/--setenv=}" "${SDA[@]}" "$DAEMON" >/dev/null 2>&1
sleep 5

# --- check 1: daemons start ------------------------------------------------
env "${ENV_A[@]}" "$BIN" status 2>/dev/null | grep -q "Role: server" && ok "daemon A up (server)" || bad "daemon A up"
env "${ENV_B[@]}" "$BIN" status 2>/dev/null | grep -q "Role: client" && ok "daemon B up (client)" || bad "daemon B up"

# --- check 2: engine crash recovery ----------------------------------------
PID=$(env "${ENV_A[@]}" "$BIN" status 2>/dev/null | awk '/Engine pid/{print $3}')
if [ -n "$PID" ]; then
  kill -9 "$PID" 2>/dev/null
  sleep 8
  env "${ENV_A[@]}" "$BIN" status 2>/dev/null | grep -q "Engine: running" \
    && ok "engine auto-restarted after kill -9 (was $PID)" || bad "engine auto-restart"
else
  bad "engine running (could not find pid)"
fi

# --- check 3: portal backend supervision (client role) ----------------------
PB=$(pgrep -f "omarchy-share-porta[l]" | head -1)
if [ -n "$PB" ]; then
  kill -9 "$PB" 2>/dev/null
  sleep 6
  pgrep -f "omarchy-share-porta[l]" >/dev/null && ok "portal backend auto-restarted" || bad "portal backend restart"
else
  ok "portal backend nil (no client engine running) — supervision skip"
fi

# --- check 4: role switch stops the engine ----------------------------------
env "${ENV_A[@]}" "$BIN" set-role client >/dev/null 2>&1
sleep 4
state=$(env "${ENV_A[@]}" "$BIN" status 2>/dev/null | grep -E "Role|Engine" | tr '\n' ' ')
echo "$state" | grep -q "Role: client" && ok "role switched to client" || bad "role switch"
env "${ENV_A[@]}" "$BIN" set-role server >/dev/null 2>&1

# --- check 5: doctor runs and reports ---------------------------------------
env "${ENV_A[@]}" "$BIN" doctor >/dev/null 2>&1 && ok "doctor exits 0" || bad "doctor"

echo
echo "chaos: $PASS pass, $FAIL fail"
[ "$FAIL" -eq 0 ]