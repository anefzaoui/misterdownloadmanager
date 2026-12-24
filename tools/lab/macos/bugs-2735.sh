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

# ---- Windows that open some time after their command, the main window out of sight: minimized as
# MDM does it (`/show minimized`: the one case main's clock knows), with macOS's yellow button, and
# covered by another app's window. A long list (3000 finished downloads), no progress window, and
# minimizing goes to the Dock, not to the menu bar.
DL="$WORK/Downloads"
WINDOWS='"show_complete":true,"show_progress":false,"show_start_dialog":false,"minimize_to_tray":false,"duplicate_action":0'
long_list() { # <data dir>: its one download, 3000 times
  python3 - "$1/downloads.json" <<'PY'
import copy, json, sys
p = sys.argv[1]
d = json.load(open(p))
one = d["items"][0]
text = json.dumps(one)
d["items"] = []
for n in range(1, 3001):
    x = json.loads(text.replace("seed.bin", f"file-{n:04}.bin"))
    x["id"] = n
    d["items"].append(x)
d["next_id"] = 3001
json.dump(d, open(p, "w"))
PY
}
cpu_ms() { ps -o cputime= -p "$PID" | awk -F'[:.]' '{n = NF; print (($(n - 2) * 60) + $(n - 1)) * 1000 + $n * 10}'; }
cpu_of() { # <name>: MDM's processor use over 30 s with nothing going on
  local a b; sleep 5; a=$(cpu_ms); sleep 30; b=$(cpu_ms)
  echo "NOTE idle, 3000 downloads, $1: $(( (b - a) / 300 )).$(( (b - a) / 30 % 10 )) % of one processor" | tee -a "$sum" "$OUT/cpu.txt"
}
out_of_sight() { # <how>
  local x y w h
  mt activate "$PID" >/dev/null; sleep 1
  case $1 in
    asked) mdm /show minimized ;;
    yellow)
      read -r x y w h < <(bounds "$MAIN")
      mt click "$((x + 34))" "$((y + 14))"; sleep 1; park ;;
    covered) mt cover 150 & COVER=$! ;;
  esac
  sleep 3
}
in_sight() {
  [ -n "${COVER:-}" ] && { kill "$COVER" 2>/dev/null; COVER=""; }
  mt activate "$PID" >/dev/null; sleep 2
}
COVER=""
windows_case() { # <asked|yellow|covered>
  local how=$1 name="late-$1.bin" url before new t0 again
  DATA="$WORK/data-$how"
  mdm_settings "$DATA" "$DL" light "$WINDOWS"
  mdm_start "$OUT/mdm-$how-seed.log" || { check FAIL "MDM started ($how, first)"; return; }
  mdm /d "$BASE/gen/4K/seed.bin" /p "$DL" /n
  for _ in $(seq 30); do [ -f "$DL/seed.bin" ] && break; sleep 0.5; done
  sleep 2; mdm_exit || true
  rm -f "$DL/seed.bin"
  long_list "$DATA" || { check FAIL "a long list was made ($how)"; return; }
  mdm_start "$OUT/mdm-$how.log" || { check FAIL "MDM started ($how)"; return; }
  shoot "$MAIN" "$OUT/$how-list.png"
  [ "$how" = asked ] && cpu_of "in sight"
  out_of_sight "$how"
  screen "$OUT/$how-out-of-sight.png"
  if [ "$how" = covered ]; then
    [ -n "$(bounds "$MAIN")" ] || check FAIL "the main window is covered, not in the Dock"
  elif [ -n "$(bounds "$MAIN")" ]; then
    check FAIL "the main window went to the Dock ($how)"
  fi
  cpu_of "$how"
  # 100 MB at 1 MB/s a connection, added as the browser's silent add: some 13 s.
  url="$BASE/gen/100M/$name?rate=1M"
  mdm /d "$url" /p "$DL" /n; sleep 3
  before=$(mine | sort)
  for _ in $(seq 120); do [ -f "$DL/$name" ] && [ ! -e "$DL/$name.mdm.part" ] && break; sleep 0.5; done
  t0=$(now_ms); new=""
  for _ in $(seq 30); do
    new=$(comm -13 <(echo "$before") <(mine | sort) | tail -1)
    [ -n "$new" ] && break
    sleep 0.5
  done
  if [ -n "$new" ]; then
    check PASS "Download complete opened with the main window out of sight ($how), $(( $(now_ms) - t0 )) ms after the file was there"
  else
    check FAIL "Download complete opened with the main window out of sight ($how; 15 s after the file was there)"
  fi
  screen "$OUT/$how-after-complete.png"
  mt windows "$PID" >"$OUT/$how-windows.txt"
  if [ "$how" = asked ]; then
    # The same address again: its question opens, and AppKit brings the main window with it. A
    # change of its look must then show: a window egui still calls minimized isn't drawn.
    if again=$(opened mdm /d "$url"); then check PASS "the question for a download added again opened ($how)"; else check FAIL "the question for a download added again opened ($how)"; fi
    sleep 4
    if [ -n "$(bounds "$MAIN")" ]; then
      shoot "$MAIN" "$OUT/back-1.png"
      mdm /show theme:aqua; sleep 4
      shoot "$MAIN" "$OUT/back-2.png"
      if [ "$(sha "$OUT/back-1.png")" = "$(sha "$OUT/back-2.png")" ]; then
        check FAIL "the main window back from the Dock is drawn (back-1.png and back-2.png are the same)"
      else
        check PASS "the main window back from the Dock is drawn"
      fi
    else
      echo "NOTE the main window stayed in the Dock: whether it is drawn again wasn't seen" | tee -a "$sum"
    fi
  fi
  in_sight
  mdm_exit || true
}
sha() { shasum -a 256 "$1" | awk '{print $1}'; }
for how in asked yellow covered; do windows_case "$how"; done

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

# ---- The other places an update can stop, and another MDM's update. <what> <own|other> <the names
# beside the app> <what must be left of them>
beside_case() {
  local n left=""
  DATA="$WORK/data-beside-$2-$(echo "$3" | tr -d ' .')"
  mdm_settings "$DATA" "$DL" follow
  [ "$2" = own ] && mkdir -p "$DATA/updates/mount"
  for n in $3; do cp -R "$APP" "${APP%.app}.$n"; done
  if mdm_start "$OUT/mdm-beside.log"; then
    for n in app.new app.old; do [ -e "${APP%.app}.$n" ] && left="$left$n "; done
    if [ "${left% }" = "$4" ]; then check PASS "$1"; else check FAIL "$1 (left: '${left% }', not '$4')"; fi
    mdm_exit || true
  else
    check FAIL "MDM started ($1)"
  fi
  rm -rf "${APP%.app}.app.new" "${APP%.app}.app.old"
}
beside_case "an update stopped after its copy: the copy is removed" own "app.new" ""
beside_case "an update stopped before or after the swap: what is set aside is removed" own "app.old" ""
beside_case "another MDM's update of the same app is left alone" other "app.new app.old" "app.new app.old"

# A disk image the person opened, MDM's own .dmg even: it stays open.
DATA="$WORK/data-person"; mdm_settings "$DATA" "$DL" follow
mkdir -p "$DATA/updates/mount" "$WORK/person"
if hdiutil attach -nobrowse -readonly -mountpoint "$WORK/person" "$WORK/update.dmg" >>"$OUT/hdiutil.txt" 2>&1 && mdm_start "$OUT/mdm-person.log"; then
  if mount | grep -q "Bugs2735/person"; then check PASS "a disk image the person opened stays open"; else check FAIL "a disk image the person opened stays open"; fi
  mdm_exit || true
else
  check FAIL "a disk image the person opened stays open (not tried)"
fi
hdiutil detach "$WORK/person" -force >/dev/null 2>&1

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
