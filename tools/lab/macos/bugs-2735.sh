#!/bin/bash
# The macOS bugs of area issue #2735, checked on GitHub's macOS runner as a person meets them:
# MDM's windows opening while its main window is in the Dock, and what an update stopped half-way
# leaves. Started by verify.sh, after its own checks.
#
#   bugs-2735.sh <Mister Download Manager.app> <labserver program> <out folder>
#
# <out>/bugs-2735.txt is the summary, one PASS or FAIL line a check; the exit code is 1 when any
# check failed.
set -u
APP=$1; LABSRV=$2; OUT=$3
WORK="$HOME/Bugs2735"
rm -rf "$WORK"; mkdir -p "$WORK" "$OUT"
MDM_EXE="$APP/Contents/MacOS/misterdownloadmanager"
# data-dir-ok: every start goes through lib.sh's mdm and mdm_start, which set MDM_DATA_DIR
. "$(dirname "$0")/lib.sh"
# Dialogs are on top of other windows (a layer above 0), which lib.sh's own leaves out.
mine() { mt windows "$PID" | awk -F'\t' '$3 < 20 && $7 > 60 {print $1}'; }
now_ms() { python3 -c 'import time; print(int(time.time() * 1000))'; }
sum="$OUT/bugs-2735.txt"; : >"$sum"
failed=0
check() { # <PASS|FAIL> <text>
  echo "$1 $2" | tee -a "$sum"
  [ "$1" = PASS ] || failed=1
}
mactool_build || { check FAIL "mactool didn't build"; exit 1; }
park
lab_start "$LABSRV" || { check FAIL "lab server"; exit 1; }

# ---- Windows that open some time after their command, the main window in the Dock.
DATA="$WORK/data"; DL="$WORK/Downloads"
# No progress window, and minimizing goes to the Dock, not to the menu bar.
mdm_settings "$DATA" "$DL" follow '"show_complete":true,"show_progress":false,"show_start_dialog":false,"minimize_to_tray":false,"duplicate_action":0'
if mdm_start "$OUT/mdm-windows.log"; then
  # 100 MB at 1 MB/s a connection: long enough to put the main window in the Dock first.
  name=dock-100M.bin
  url="$BASE/gen/100M/$name?rate=1M"
  mdm /d "$url" /p "$DL" /n
  mdm /show minimized; sleep 3
  mt windows "$PID" >"$OUT/windows-minimized.txt"
  screen "$OUT/screen-in-the-dock.png"
  before=$(mine | sort)
  if [ -f "$DL/$name" ] && [ ! -e "$DL/$name.mdm.part" ]; then
    check FAIL "the download was still going when the main window went to the Dock"
  fi
  for _ in $(seq 120); do [ -f "$DL/$name" ] && [ ! -e "$DL/$name.mdm.part" ] && break; sleep 0.5; done
  t0=$(now_ms); new=""
  for _ in $(seq 30); do
    new=$(comm -13 <(echo "$before") <(mine | sort) | tail -1)
    [ -n "$new" ] && break
    sleep 0.5
  done
  if [ -n "$new" ]; then
    check PASS "Download complete opened with the main window in the Dock ($(( $(now_ms) - t0 )) ms after the file was there)"
    sleep 1; shoot "$new" "$OUT/complete.png"
  else
    check FAIL "Download complete opened with the main window in the Dock (15 s after the file was there)"
  fi
  screen "$OUT/screen-after-complete.png"
  mt windows "$PID" >"$OUT/windows-after-complete.txt"
  mdm /show minimized; sleep 2
  if again=$(opened mdm /d "$url"); then
    check PASS "a download added again opened its window with the main window in the Dock"
    sleep 1; shoot "$again" "$OUT/duplicate.png"
  else
    check FAIL "a download added again opened its window with the main window in the Dock (15 s)"
  fi
  screen "$OUT/screen-after-duplicate.png"
  mdm_exit || true
else
  check FAIL "MDM started (windows)"
fi

# ---- An update stopped half-way: its disk image open in MDM's data folder with a file of it in
# use, and the half-copied app beside MDM.
DATA="$WORK/data-update"
mdm_settings "$DATA" "$DL" follow
mount="$DATA/updates/mount"; staged="$APP.new"
mkdir -p "$mount" "$WORK/image" "$staged/Contents"
head -c 1048576 /dev/urandom >"$WORK/image/app.bin"
echo half >"$staged/Contents/half"
if hdiutil makehybrid -hfs -o "$WORK/update.dmg" "$WORK/image" >"$OUT/hdiutil.txt" 2>&1 \
   && hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$WORK/update.dmg" >>"$OUT/hdiutil.txt" 2>&1; then
  tail -f "$mount/app.bin" >/dev/null 2>&1 &
  reader=$!
  # When the image is gone, whether or not MDM has its window yet.
  : >"$OUT/image-closed-at.txt"; t0=$(now_ms)
  ( for _ in $(seq 300); do
      mount | grep -q "updates/mount" || { now_ms >"$OUT/image-closed-at.txt"; break; }
      sleep 0.1
    done ) &
  watcher=$!
  if mdm_start "$OUT/mdm-update.log"; then
    # mdm_start waits 2 s once the window is there.
    echo "main window after about $(( $(now_ms) - t0 - 2000 )) ms" | tee "$OUT/start-times.txt"
    wait "$watcher"
    closed=$(cat "$OUT/image-closed-at.txt")
    [ -n "$closed" ] && echo "image closed after $(( closed - t0 )) ms" | tee -a "$OUT/start-times.txt"
    sleep 2 # the half-copied app and the folder go right after it
    if mount | grep -q "updates/mount"; then
      check FAIL "MDM's start closed the disk image of a stopped update ($(mount | grep 'updates/mount'))"
    else
      check PASS "MDM's start closed the disk image of a stopped update"
    fi
    if [ -e "$staged" ]; then check FAIL "MDM's start removed the half-copied app"; else check PASS "MDM's start removed the half-copied app"; fi
    if [ -e "$DATA/updates" ]; then check FAIL "MDM's start removed the update's folder"; else check PASS "MDM's start removed the update's folder"; fi
    mdm_exit || true
  else
    check FAIL "MDM started (a stopped update)"
  fi
  kill "$reader" 2>/dev/null
  mount | grep -q "updates/mount" && hdiutil detach "$mount" -force >/dev/null 2>&1
else
  check FAIL "a test disk image opened ($(tail -2 "$OUT/hdiutil.txt" | tr '\n' ' '))"
fi
rm -rf "$staged"

# ---- The network notice for the local network, light and dark (pictures; made-up facts).
export MDM_TEST_NETCHECK=local
for look in light dark de ar; do
  DATA="$WORK/data-$look"
  case $look in
    light | dark) mdm_settings "$DATA" "$DL" "$look" ;;
    *) mdm_settings "$DATA" "$DL" light "\"language\":\"$look\"" ;;
  esac
  if mdm_start "$OUT/mdm-$look.log" && notice=$(opened mdm /show netcheck); then
    sleep 1; park; shoot "$notice" "$OUT/local-network-$look.png"
    check PASS "the network notice opened ($look)"
  else
    check FAIL "the network notice opened ($look)"
  fi
  kill -0 "$PID" 2>/dev/null && { mdm_exit || true; }
done
unset MDM_TEST_NETCHECK

lab_stop
for d in "$WORK"/data*; do [ -d "$d/logs" ] && cp -R "$d/logs" "$OUT/logs-$(basename "$d")"; done
rm -rf "$DL"
echo; cat "$sum"
exit $failed
