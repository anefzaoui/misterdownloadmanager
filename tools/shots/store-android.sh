#!/usr/bin/env bash
# The raw phone screens behind the store pictures, in one language: real downloads of open files
# (Blender's films and program, Debian, Ubuntu, Project Gutenberg, Wikimedia Commons), reached
# as a person reaches them or through the debug build's test extra. Run by
# .github/workflows/store-shots.yml (branch store-art/capture only, never merged).
#
#   tools/shots/store-android.sh <debug apk> <out folder> "<language> <language> ..."
#
# Each language's screens go to <out folder>/<language>/. What doesn't change with the language is
# fetched once: the list's three finished files, the browser's block lists.
#
# STORE_ONLY picks parts (default: all of `detail settings quality torrent queues browser list`).
set -uo pipefail
APK=$1
ROOT=$2
LANGS=$3
ONLY=${STORE_ONLY:-detail settings quality torrent queues browser list}
PKG=com.misterdownloadmanager.android.debug
ACTIVITY=com.misterdownloadmanager.android.MainActivity
TEST=com.misterdownloadmanager.android.TEST_DOWNLOAD
. "$(dirname "$0")/../android/device.sh"

device_arg() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
send() { adb shell am start -n "$PKG/$ACTIVITY" --es "$TEST" "$(device_arg "$1")" > /dev/null; sleep 1; }
show() { send "show:$1"; sleep "${2:-3}"; }
back() { adb shell input keyevent KEYCODE_BACK; sleep 2; }
night() { adb shell cmd uimode night "$1" > /dev/null; sleep 4; }
shot() { adb exec-out screencap -p > "$OUT/$1.png"; echo "shot $1"; }
share() {
  adb shell am start -n "$PKG/$ACTIVITY" -a android.intent.action.SEND -t text/plain \
    --es android.intent.extra.TEXT "$(device_arg "$1")" > /dev/null
  sleep 5
}
# x as in a left-to-right screen: mirrored for a right-to-left language.
language() {
  L=$1
  OUT=$ROOT/$L
  mkdir -p "$OUT"
  echo "== $L"
  case $L in ar|fa|he|ur|ckb|ug|ps|sd) RTL=1 ;; *) RTL=0 ;; esac
  # Wikimedia's own code of the language, where it isn't MDM's.
  case $L in es-mx) WIKI=es ;; fr-ca) WIKI=fr ;; fil) WIKI=tl ;; *) WIKI=$L ;; esac
  case $L in en|ar) adb shell settings put system time_12_24 12 ;; *) adb shell settings put system time_12_24 24 ;; esac
}
tap() { local x=$1; [ $RTL = 1 ] && x=$((1080 - x)); adb shell input tap "$x" "$2"; sleep "${3:-2}"; }
# The raw screen (RGBA after a 16-byte head) through a few lines of Python: `look boxes` prints the
# y of each ticked box in the files' column, `look counted` succeeds when the browser's shield has
# its count under it.
look() {
  adb exec-out screencap > "$OUT/.screen.raw"
  python3 -I - "$1" "$RTL" "$OUT/.screen.raw" <<'PY'
import struct, sys
what, rtl, b = sys.argv[1], sys.argv[2] == "1", open(sys.argv[3], "rb").read()
w, h = struct.unpack("<II", b[:8]); o = len(b) - w * h * 4
def blue(x, y):
    i = o + (y * w + (w - 1 - x if rtl else x)) * 4; r, g, u = b[i:i + 3]
    return u > 170 and u - r > 90 and u - g > 40
if what == "boxes":
    runs = []
    for y in range(500, h - 250):
        if blue(58, y):
            if runs and y - runs[-1][1] <= 3: runs[-1][1] = y
            else: runs.append([y, y])
    print(*[(a + z) // 2 for a, z in runs if 25 < z - a < 70])
else:
    n = sum(blue(x, y) for y in range(238, 264) for x in range(930, 1075))
    print("blue under the shield:", n, file=sys.stderr)
    sys.exit(n < 40)
PY
  local r=$?
  rm -f "$OUT/.screen.raw"
  return $r
}
want() { case " $ONLY " in *" $1 "*) return 0 ;; esac; return 1; }

# The app's data cleared, the language chosen, the speed limiter at `$1` KB/s (0: off).
seed() {
  python3 -I - "$L" "$1" "${2:-}" <<'PY' > "$OUT/.seed.json"
import json, sys
lang, kb, items = sys.argv[1], int(sys.argv[2]), sys.argv[3]
def queue(name, sync, at):
    return dict(name=name, files_at_once=4, items=[], sync=sync, schedule=dict(
        start_on_startup=False, start_at=at, days=[True] * 7, stop_at=None, retries=None, once=None,
        open_when_done=None, hang_up=False, exit_when_done=False, turn_off=None, force_close=False, wake=False))
d = json.load(open(items)) if items else dict(next_id=1, items=[], version=2, settings={},
    queues=[queue("Main download queue", False, [2, 0, 0]), queue("Synchronization queue", True, None)])
d["settings"].update(language=lang, language_asked=True, helpers_asked=True, extension_never_ask=True,
    show_progress=False, show_complete=False, update_check=False, speed_limit_on=kb > 0, limiter_on_startup=kb > 0,
    speed_limit_kb=kb or 10)
print(json.dumps(d))
PY
  adb push "$OUT/.seed.json" /data/local/tmp/mdm-seed.json > /dev/null
  adb shell chmod 644 /data/local/tmp/mdm-seed.json
  adb shell run-as "$PKG" mkdir -p files/mdm
  adb shell run-as "$PKG" cp /data/local/tmp/mdm-seed.json files/mdm/downloads.json
  rm -f "$OUT/.seed.json"
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 12
}
stop_app() {
  adb shell input keyevent KEYCODE_HOME; sleep 8
  adb shell am force-stop "$PKG"; sleep 3
}
fresh() {
  stop_app
  adb shell pm clear "$PKG" > /dev/null
  adb shell rm -rf /sdcard/Download/MisterDownloadManager
  adb shell pm grant "$PKG" android.permission.POST_NOTIFICATIONS || true
  seed "$1"
}
in_downloads() { adb shell find /sdcard/Download/MisterDownloadManager -name "$1" 2> /dev/null | grep -q .; }

adb install -r "$APK" > /dev/null || exit 1
adb shell settings put system accelerometer_rotation 0
adb shell settings put system font_scale 1.0
# 2337 rows of the app once the status bar (126) and the gesture bar (63) are cut, as in the
# first set's captures (1080 x 2400 with a status bar of 63 and no gesture bar).
adb shell wm size 1080x2526
sleep 5
adb shell settings put global sysui_demo_allowed 1
demo() { adb shell am broadcast -a com.android.systemui.demo -e command "$@" > /dev/null; }
demo enter; demo clock -e hhmm 0941
demo network -e wifi show -e level 4; demo network -e mobile hide
demo battery -e level 100 -e plugged false; demo notifications -e visible false

SINTEL=https://ftp.halifax.rwth-aachen.de/blender/demo/movies/Sintel.2010.1080p.mkv
# Blender's own server refuses some runs: a mirror then, never a row with an error.
BLENDER=
for u in https://ftp.halifax.rwth-aachen.de/blender/release/Blender4.2 https://mirrors.dotsrc.org/blender/release/Blender4.2 \
         https://download.blender.org/release/Blender4.2; do
  if curl -sf -m 20 -r 0-99999 -o /dev/null "$u/blender-4.2.3-windows-x64.zip"; then BLENDER=$u; break; fi
done
echo "Blender from ${BLENDER:-nowhere}"
[ -n "$BLENDER" ] || exit 1

if want list; then
  # shellcheck disable=SC2086
  set -- $LANGS
  language "$1"
  fresh 0
  night no
  send "$SINTEL"
  sleep 3
  send https://www.gutenberg.org/cache/epub/1342/pg1342-images-3.epub
  sleep 3
  send "$BLENDER/blender-4.2.3-windows-x64.zip"
  for f in pg1342-images-3.epub blender-4.2.3-windows-x64.zip Sintel.2010.1080p.mkv; do
    wait_for 400 in_downloads "$f" || echo "note: $f isn't in yet"
  done
  sleep 15
  shot list-three
  stop_app
  adb shell run-as "$PKG" cat files/mdm/downloads.json > "$ROOT/state.json"
  for l in $LANGS; do
    language "$l"
    # The languages before it leave parts of their unfinished files, and their resume states in the
    # app's own storage: either one takes the name, and the next file is "... (1)". Only the three stay.
    stop_app
    for f in debian-13 ubuntu-24 blender-4.2.3-linux; do
      adb shell "find /sdcard/Download/MisterDownloadManager -depth -name '$f*' -exec rm -rf {} +" 2> /dev/null
    done
    adb shell "run-as $PKG find files -name '*.mdm.json' -delete"
    echo "states left: $(adb shell "run-as $PKG find files -name '*.mdm.json'" | wc -l)"
    adb shell find /sdcard/Download/MisterDownloadManager
    night no
    seed 5800 "$ROOT/state.json"
    send https://cdimage.debian.org/debian-cd/current/amd64/iso-cd/debian-13.8.0-amd64-netinst.iso
    sleep 75
    show pause:debian-13.8.0-amd64-netinst.iso 3
    send https://releases.ubuntu.com/24.04/ubuntu-24.04.4-desktop-amd64.iso
    sleep 25
    send https://releases.ubuntu.com/24.04/ubuntu-24.04.5-live-server-amd64.iso
    sleep 10
    send "$BLENDER/blender-4.2.3-linux-x64.tar.xz"
    sleep 45
    show phone-tab:downloads 4
    shot light-list
    night yes
    shot dark-list
  done
fi
for l in $LANGS; do
  language "$l"
  if want detail; then
    fresh 2800
    night no
    send "$SINTEL"
    sleep 95
    show progress 4
    shot light-detail
  fi
  if want settings; then
    want detail || fresh 0
    back
    night no
    show phone-tab:settings 4
    shot light-settings
  fi
  if want quality; then
    fresh 0
    night yes
    show video-page:https://archive.org/details/BigBuckBunny_124 60
    shot dark-video-page
    tap 540 975 4
    shot dark-quality
  fi
  if want torrent; then
    fresh 0
    night no
    share 'magnet:?xt=urn:btih:08ada5a7a6183aae1e09d831df6748d566095a10&dn=Sintel&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&tr=udp%3A%2F%2Fexplodie.org%3A6969&tr=udp%3A%2F%2Ftracker.torrent.eu.org%3A451&tr=wss%3A%2F%2Ftracker.btorrent.xyz&ws=https%3A%2F%2Fwebtorrent.io%2Ftorrents%2F'
    sleep 45
    shot light-torrent-all
    # Choose files, the torrent's own page of files.
    tap 540 1205 4
    shot light-torrent-files
    # Only the English subtitles kept (and the film): the others' boxes emptied, by where they are.
    # shellcheck disable=SC2046
    set -- $(look boxes)
    echo "boxes at $*"
    for y in "${2:-}" "${4:-}" "${5:-}" "${6:-}"; do [ -n "$y" ] && tap 73 "$y" 1; done
    sleep 2
    shot light-torrent
  fi
  if want queues; then
    fresh 0
    night yes
    for u in "$BLENDER/blender-4.2.3-macos-arm64.dmg" https://download.blender.org/durian/movies/Sintel.2010.1080p.mkv.zip; do
      share "$u"
      sleep 6
      shot "queues-add-$(basename "$u")"
      tap_sheet_main
      sleep 4
      # Which queue: the main one is picked.
      tap_sheet_main
      sleep 3
    done
    show phone-tab:queues 4
    shot dark-queues
    tap 400 420 4
    shot dark-scheduler
  fi
  if want browser; then
    if [ -z "${LISTS_IN:-}" ]; then fresh 0; else stop_app; seed 0; fi
    night no
    adb shell am start -n "$PKG/$ACTIVITY" --ez com.misterdownloadmanager.android.OPEN_BROWSER true \
      --es com.misterdownloadmanager.android.BROWSER_URL "$(device_arg "https://commons.wikimedia.org/wiki/File:Big_Buck_Bunny_4K.webm?uselang=$WIKI")" > /dev/null
    # The block lists come first; then the page once more, so what they block is counted.
    sleep "$([ -z "${LISTS_IN:-}" ] && echo 75 || echo 20)"
    LISTS_IN=yes
    shot light-browser-lists
    # What the page asks for differs from visit to visit: up to six, until the shield has a count.
    for k in 1 2 3 4 5 6; do
      adb shell am force-stop "$PKG"
      sleep 3
      adb shell am start -n "$PKG/$ACTIVITY" --ez com.misterdownloadmanager.android.OPEN_BROWSER true \
        --es com.misterdownloadmanager.android.BROWSER_URL "$(device_arg "https://commons.wikimedia.org/wiki/File:Big_Buck_Bunny_4K.webm?uselang=$WIKI")" > /dev/null
      sleep 45
      look counted && break
    done
    shot light-browser-0
    for k in 1 2 3; do
      adb shell input swipe 540 1500 540 1400 600
      sleep 4
      shot "light-browser-$k"
    done
  fi
done
adb shell run-as "$PKG" cat files/mdm/logs/mdm.log > "$ROOT/app.log" 2> /dev/null || true
exit 0
