#!/usr/bin/env bash
# smoke.sh: isolated-HOME smoke of the RELEASE build. Required when a change touches startup, the
# database, the mock server, trace, IPC, secrets or the gateway. UI steps are not scripted: docs/product/smoke-checklist.md.
#
#   scripts/smoke.sh [path/to/spanbay]        (default: $SPANBAY_BIN, then target/release/spanbay)
#
# A relative binary path resolves against the repository root (the script cds there first).
#
# Never touches the real data directory: HOME (and XDG_*) point into a fresh `mktemp -d` and the script refuses to run
# when another `spanbay` process exists (it would also be the target of the quit step). Steps:
#   1 launch once to create the database, wait for the schema, quit gracefully
#   2 seed (sqlite3): a workspace row and `ai` settings with gateway.enabled_on_start=true on a free port
#   3 launch from the seeded data directory: process stays alive, GET /health answers 200 (gateway auto-start),
#     data-directory modes (directories 0700, files 0600), graceful quit exits 0 and frees the port
#   4 relaunch: the seeded workspace reads back through a read-only SQLite query, graceful quit exits 0
#   5 macOS: pure-Rust GPUI runtime creates zero WebKit website data (neither real nor isolated)
# The expected schema version comes from `cargo xtask schema-fingerprint` (the binary must be built from these sources).
# Graceful quit = NSRunningApplication.terminate on macOS; on Linux, the idle first launch closes the X11 window via a
# genuine ICCCM WM_DELETE_WINDOW message (xdotool windowquit when available, else Python+libX11, else wmctrl -ic; never
# `xdotool windowclose`, which calls XDestroyWindow and bypasses WM_DELETE_WINDOW), while gateway-running launches stop
# via SIGTERM (handled cleanly by spanbay's Unix termination listener, just like macOS NSRunningApplication.terminate).
# Needs a display on Linux (xvfb-run is used when there is none). When no X11 window-close tool exists for the first
# launch, it falls back to SIGTERM.
#
# Exit codes: 0 every step passed (skipped steps are listed), 1 a step failed or the binary/tools are absent.

# No `set -e`: every step ends in an explicit `|| die`, and `wait "$PID"; QUIT_CODE=$?` must survive a non-zero exit
# so it can be reported as "exit code N, expected 0".
set -u
cd "$(dirname "$0")/.." || exit 1
ROOT=$PWD
OS=$(uname -s)

DB_TIMEOUT_S=40     # database file and schema version after the first launch
HEALTH_TIMEOUT_S=30 # gateway auto-start after the seeded launch
WINDOW_TIMEOUT_S=20 # X11 window mapping before graceful window close on Linux
QUIT_TIMEOUT_S=20   # process exit after a graceful quit
SETTLE_S=3          # a launch that survives this long counts as started
SCHEMA_SETTLE_S=1   # let the first launch finish its startup writes after the schema appears
POLL_S=0.25
# A stored `ai` section version the app accepts; see SETTINGS_VERSION in crates/spanbay-model/src/settings/mod.rs.
AI_SETTINGS_VERSION=2

BIN=${1:-${SPANBAY_BIN:-$ROOT/target/release/spanbay}}
STEPS_SKIPPED=()
H=""
PID=""

die() {
  echo "FAIL: $*" >&2
  # The isolated HOME is deleted on exit; keep both stdout/stderr and spanbay.log visible in CI.
  [ -n "$H" ] && [ -s "$H/app.log" ] && { echo "--- last 40 lines of $H/app.log" >&2; tail -n 40 "$H/app.log" >&2; }
  [ -n "${DATA:-}" ] && [ -s "$DATA/logs/spanbay.log" ] && {
    echo "--- last 40 lines of $DATA/logs/spanbay.log" >&2
    tail -n 40 "$DATA/logs/spanbay.log" >&2
  }
  exit 1
}
ok() { echo "ok:   $*"; }
skip() { # skip <step>: list it once in the final SKIPPED line
  local s # the `+` expansion keeps bash 3.2 (macOS /bin/bash) quiet about an empty array under `set -u`
  for s in ${STEPS_SKIPPED[@]+"${STEPS_SKIPPED[@]}"}; do [ "$s" = "$1" ] && return; done
  STEPS_SKIPPED+=("$1")
}
indent_lines() { printf '\n  %s' "${1//$'\n'/$'\n  '}"; } # one indented line per path, spaces kept
cleanup() {
  [ -n "$PID" ] && kill -0 "$PID" 2>/dev/null && kill -KILL "$PID" 2>/dev/null
  # Optional CI diagnostic copy: preserve app.log and spanbay.log before the isolated HOME is removed.
  if [ -n "${SPANBAY_SMOKE_LOG:-}" ] && [ -n "$H" ]; then
    mkdir -p "$(dirname "$SPANBAY_SMOKE_LOG")" 2>/dev/null || true
    {
      if [ -s "$H/app.log" ]; then
        echo "=== stdout/stderr ($H/app.log) ==="
        cat "$H/app.log"
      fi
      if [ -n "${DATA:-}" ] && [ -s "$DATA/logs/spanbay.log" ]; then
        echo "=== diagnostic log ($DATA/logs/spanbay.log) ==="
        cat "$DATA/logs/spanbay.log"
      fi
    } >"$SPANBAY_SMOKE_LOG" 2>/dev/null || true
    [ -s "$SPANBAY_SMOKE_LOG" ] || rm -f "$SPANBAY_SMOKE_LOG" 2>/dev/null || true
  fi
  local tmp=${TMPDIR:-/tmp}
  case "$H" in "${tmp%/}"/*|/tmp/*|/var/folders/*) rm -rf "$H" ;; esac
}
trap cleanup EXIT

[ -x "$BIN" ] || die "binary not found: $BIN (build it first: cargo build --release -p spanbay-gpui --locked; or pass the path)"
command -v sqlite3 >/dev/null || die "sqlite3 is required to seed and read back the database"
command -v curl >/dev/null || die "curl is required"
pgrep -x spanbay >/dev/null && die "another spanbay process is running; quit it first (this script would not touch it)"
if [ "$OS" = Linux ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  command -v xvfb-run >/dev/null && exec xvfb-run -a "$ROOT/scripts/smoke.sh" "$@"
  die "no display: set DISPLAY or install xvfb-run"
fi
# Before launching anything: compute expected schema fingerprint via pure-Rust xtask (no Node required).
want=$(cargo run -q -p xtask --locked -- schema-fingerprint) || die "cannot compute the schema fingerprint"

H=$(mktemp -d) || die "mktemp failed"
case "$OS" in
  Darwin) DATA="$H/Library/Application Support/com.spanbay.desktop" ;;
  Linux) DATA="$H/.local/share/com.spanbay.desktop" ;;
  *) die "unsupported OS $OS" ;;
esac
DB="$DATA/spanbay.sqlite3"
REAL_WEBKIT="$HOME/Library/WebKit/spanbay" # must stay untouched for the whole run
MARK=$H/.smoke-start
: >"$MARK"

launch() {
  # CFFIXED_USER_HOME as well as HOME: WebKit resolves its data directory through CoreFoundation and ignores HOME alone.
  # SPANBAY_DATA_DIR is dropped so the release build uses its default directory under $H; the client-tool config
  # variables are dropped so no client config outside $H is visible to the app (docs/development.md §4).
  env -u SPANBAY_DATA_DIR -u CLAUDE_CONFIG_DIR -u CODEX_HOME -u GEMINI_CLI_HOME \
    HOME="$H" CFFIXED_USER_HOME="$H" XDG_DATA_HOME="$H/.local/share" XDG_CONFIG_HOME="$H/.config" XDG_CACHE_HOME="$H/.cache" \
    "$BIN" >>"$H/app.log" 2>&1 &
  PID=$!
}
until_true() { # until_true <seconds> <command...>
  local end=$((SECONDS + $1)); shift
  while ! "$@" 2>/dev/null; do [ $SECONDS -ge $end ] && return 1; sleep "$POLL_S"; done
}
alive() { kill -0 "$PID" 2>/dev/null; }
gone() { ! alive; }
send_wm_delete_window() { # send ICCCM WM_PROTOCOLS/WM_DELETE_WINDOW to X11 window $1
  local w="$1"
  if command -v xdotool >/dev/null && xdotool help 2>&1 | grep -qw windowquit; then
    xdotool windowquit "$w"
    return $?
  fi
  if command -v python3 >/dev/null; then
    python3 - "$w" <<'PY'
import ctypes, sys

wid = int(sys.argv[1], 0)
x11 = ctypes.CDLL("libX11.so.6")
x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
x11.XOpenDisplay.restype = ctypes.c_void_p
x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x11.XInternAtom.restype = ctypes.c_ulong
x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.c_void_p]
x11.XSendEvent.restype = ctypes.c_int
x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
x11.XCloseDisplay.argtypes = [ctypes.c_void_p]

class ClientMessageData(ctypes.Union):
    _fields_ = [("b", ctypes.c_char * 20), ("s", ctypes.c_short * 10), ("l", ctypes.c_long * 5)]

class XClientMessageEvent(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_int),
        ("serial", ctypes.c_ulong),
        ("send_event", ctypes.c_int),
        ("display", ctypes.c_void_p),
        ("window", ctypes.c_ulong),
        ("message_type", ctypes.c_ulong),
        ("format", ctypes.c_int),
        ("data", ClientMessageData),
    ]

class XEvent(ctypes.Union):
    _fields_ = [("xclient", XClientMessageEvent), ("pad", ctypes.c_long * 24)]

dpy = x11.XOpenDisplay(None)
if not dpy:
    sys.stderr.write("[smoke] XOpenDisplay failed\n")
    sys.exit(1)
try:
    wm_protocols = x11.XInternAtom(dpy, b"WM_PROTOCOLS", 0)
    wm_delete = x11.XInternAtom(dpy, b"WM_DELETE_WINDOW", 0)
    ev = XEvent()
    ev.xclient.type = 33  # ClientMessage
    ev.xclient.send_event = 1
    ev.xclient.display = dpy
    ev.xclient.window = wid
    ev.xclient.message_type = wm_protocols
    ev.xclient.format = 32
    ev.xclient.data.l[0] = wm_delete
    ev.xclient.data.l[1] = 0  # CurrentTime
    if not wm_protocols or not wm_delete:
        sys.stderr.write("[smoke] XInternAtom failed\n")
        sys.exit(1)
    if x11.XSendEvent(dpy, wid, 0, 0, ctypes.byref(ev)) == 0:
        sys.stderr.write("[smoke] XSendEvent(WM_DELETE_WINDOW) failed\n")
        sys.exit(1)
    x11.XSync(dpy, 0)
finally:
    x11.XCloseDisplay(dpy)
PY
    return $?
  fi
  if command -v wmctrl >/dev/null; then
    wmctrl -ic "$w"
    return $?
  fi
  return 127
}
find_x11_window() { # find top-level managed X11 window ID for $PID
  local w="" cand cpid
  if command -v xprop >/dev/null; then
    for cand in $(xprop -root _NET_CLIENT_LIST 2>/dev/null | sed -n 's/.*# //p' | tr ',' ' '); do
      cpid=$(xprop -id "$cand" _NET_WM_PID 2>/dev/null | awk '/= /{print $NF; exit}')
      if [ "$cpid" = "$PID" ]; then
        printf '%s\n' "$cand"
        return 0
      fi
    done
  fi
  if command -v xdotool >/dev/null; then
    w=$(xdotool search --onlyvisible --pid "$PID" 2>/dev/null | head -n 1 || true)
    if [ -n "$w" ]; then
      printf '%s\n' "$w"
      return 0
    fi
  fi
  if command -v wmctrl >/dev/null; then
    w=$(wmctrl -lp 2>/dev/null | awk -v p="$PID" '$3 == p { print $1; exit }')
    if [ -n "$w" ]; then
      printf '%s\n' "$w"
      return 0
    fi
  fi
  return 1
}
quit_app() { # quit_app <window|terminate>; sets QUIT_CODE and QUIT_ERR
  local mode="${1:-terminate}"
  QUIT_CODE=""
  QUIT_ERR=""
  case "$OS" in
    Darwin) osascript -l JavaScript -e "ObjC.import('AppKit'); \$.NSRunningApplication.runningApplicationWithProcessIdentifier($PID).terminate" >>"$H/app.log" 2>&1 ;;
    Linux)
      if [ "$mode" = "window" ]; then
        local w="" end=$((SECONDS + WINDOW_TIMEOUT_S))
        while alive; do
          w=$(find_x11_window || true)
          [ -n "$w" ] && break
          [ "$SECONDS" -ge "$end" ] && break
          sleep "$POLL_S"
        done
        if [ -z "$w" ]; then
          {
            echo "[smoke] X11 window discovery failed (wanted pid $PID):"
            command -v xdotool >/dev/null && { echo "--- xdotool search --pid $PID ---"; xdotool search --pid "$PID" 2>&1 || true; }
            command -v xprop >/dev/null && { echo "--- xprop -root _NET_CLIENT_LIST ---"; xprop -root _NET_CLIENT_LIST 2>&1 || true; }
            command -v xwininfo >/dev/null && { echo "--- xwininfo -root -tree ---"; xwininfo -root -tree 2>&1 || true; }
          } >>"$H/app.log"
          QUIT_ERR="no window for pid $PID to close"; kill -KILL "$PID" 2>/dev/null; wait "$PID" 2>/dev/null; return 1
        fi
        if ! send_wm_delete_window "$w" >>"$H/app.log" 2>&1; then
          skip "X11 WM_DELETE_WINDOW close (falling back to SIGTERM)"
          kill -TERM "$PID"
        fi
      else
        kill -TERM "$PID"
      fi ;;
  esac
  if ! until_true "$QUIT_TIMEOUT_S" gone; then
    {
      echo "[smoke] graceful quit timed out after ${QUIT_TIMEOUT_S}s (os=$OS mode=$mode pid=$PID)"
      ps -p "$PID" -o pid,ppid,stat,etime,comm 2>&1 || true
      if [ "$OS" = Linux ]; then
        command -v xprop >/dev/null && { echo "--- xprop -root _NET_CLIENT_LIST ---"; xprop -root _NET_CLIENT_LIST 2>&1 || true; }
      fi
    } >>"$H/app.log"
    kill -KILL "$PID" 2>/dev/null
    wait "$PID" 2>/dev/null
    return 1
  fi
  wait "$PID"; QUIT_CODE=$?
}
quit_ok() { # quit_ok <step> [window|terminate]
  local step="$1" mode="${2:-terminate}"
  quit_app "$mode" || die "$step: ${QUIT_ERR:-the app did not exit within $QUIT_TIMEOUT_S s of a graceful quit}"
  [ "$QUIT_CODE" = 0 ] || die "$step: exit code $QUIT_CODE, expected 0"
  ok "$step: exited cleanly"
}

# 1 ── bootstrap: create the database
launch
until_true "$DB_TIMEOUT_S" test -f "$DB" || die "no database created in $DATA within $DB_TIMEOUT_S s (app log: $H/app.log)"
schema() { sqlite3 -readonly "$DB" 'PRAGMA user_version' 2>/dev/null; }
schema_ready() { [ "$(schema)" = "$want" ]; }
until_true "$DB_TIMEOUT_S" schema_ready || die "database schema is '$(schema)', the sources expect $want: the binary is older than the sources, rebuild it"
sleep "$SCHEMA_SETTLE_S"
alive || die "app exited during the first launch (see $H/app.log)"
quit_ok "first launch" window

# 2 ── seed
PORT=$(cargo run -q -p xtask --locked -- free-port) || die "no free port"
sqlite3 "$DB" "
INSERT OR REPLACE INTO app_settings (section, version, value_json, updated_at_ms)
  VALUES ('ai', $AI_SETTINGS_VERSION, '{\"gateway\":{\"enabled_on_start\":true,\"port\":$PORT},\"agent\":{\"global_instructions\":\"Smoke: answer briefly.\",\"default_permission_mode\":\"ask\"}}', strftime('%s','now') * 1000);
INSERT INTO workspaces (id, name) VALUES ('ws-smoke-seed', 'Smoke seeded workspace');
" || die "seeding failed"
ok "seeded workspace, gateway auto-start on port $PORT and the agent's global instructions and default permission mode"

# 3 ── seeded launch
launch
sleep "$SETTLE_S"
alive || die "app exited within $SETTLE_S s of the seeded launch (see $H/app.log)"
ok "process alive after $SETTLE_S s"
until_true "$HEALTH_TIMEOUT_S" curl -fsS --max-time 2 -o /dev/null "http://127.0.0.1:$PORT/health" || die "GET /health on port $PORT never answered 200: the gateway did not auto-start (app log: $H/app.log)"
ok "GET /health 200 on 127.0.0.1:$PORT"
bad=$(find "$DATA" -type d ! -perm 0700 -print -o -type f ! -perm 0600 -print)
[ -z "$bad" ] || die "data directory modes (want dirs 0700, files 0600):$(indent_lines "$bad")"
ok "data directory modes (dirs 0700, files 0600)"
quit_ok "seeded launch" terminate
curl -fsS --max-time 2 -o /dev/null "http://127.0.0.1:$PORT/health" 2>/dev/null && die "gateway still answers on port $PORT after quit"
ok "gateway port released after quit"

# 4 ── relaunch and read back
launch
sleep "$SETTLE_S"
alive || die "app exited within $SETTLE_S s of the relaunch (see $H/app.log)"
name=$(sqlite3 -readonly "$DB" "SELECT name FROM workspaces WHERE id = 'ws-smoke-seed'")
[ "$name" = "Smoke seeded workspace" ] || die "seeded workspace not read back (got '${name}')"
ok "seeded workspace read back after relaunch"
agent=$(sqlite3 -readonly "$DB" "SELECT json_extract(value_json, '\$.agent.global_instructions') || '|' || json_extract(value_json, '\$.agent.default_permission_mode') FROM app_settings WHERE section = 'ai'")
[ "$agent" = "Smoke: answer briefly.|ask" ] || die "agent settings not kept across launches (got '${agent}')"
ok "agent global instructions and default permission mode kept across launches"
quit_ok "relaunch" terminate

# 5 ── Pure-Rust GPUI creates zero WebKit website data (neither real nor isolated HOME)
if [ "$OS" = Darwin ]; then
  touched=""
  [ ! -d "$REAL_WEBKIT" ] || touched=$(find "$REAL_WEBKIT" -newer "$MARK" -print 2>/dev/null)
  [ -z "$touched" ] || die "the app wrote into the real WebKit data directory $REAL_WEBKIT:$(indent_lines "$touched")"
  [ ! -d "$H/Library/WebKit/spanbay" ] || die "unexpected WebKit website data created under $H/Library/WebKit/spanbay"
  ok "zero WebKit data created (pure-Rust GPUI shell verified; real $REAL_WEBKIT untouched)"
fi

[ ${#STEPS_SKIPPED[@]} -eq 0 ] || echo "SKIPPED: ${STEPS_SKIPPED[*]}"
echo "smoke ok ($BIN)"
