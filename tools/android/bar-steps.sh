# The browser's address bar at the bottom (BrowserActivity.kt placeBar) in the emulator, for
# tools/android/smoke.sh and the pictures of tools/shots/android.sh, sourced by them after device.sh.
#
# Needs $PKG, $ACTIVITY, $TEST and $OUT, `fail`, `shot` and `device_arg` of the script, and the lab server.

# A page longer than the screen.
BAR_PAGE="http://10.0.2.2:8090/page?title=Field%20recordings&files=60"

# The page opened in a new tab; `$1`: another one than BAR_PAGE.
bar_open() {
  adb shell am start -n "$PKG/$ACTIVITY" --ez com.misterdownloadmanager.android.OPEN_BROWSER true \
    --es com.misterdownloadmanager.android.BROWSER_URL "$(device_arg "${1:-$BAR_PAGE}")" > /dev/null
}

# Where the field typed in is, in thousandths of the screen's height: its top, its bottom. The last
# one on the screen (find in page has one too, over the address). Ends with 3 when there is none.
bar_at() {
  adb shell "rm -f /sdcard/mdm-views.xml; uiautomator dump /sdcard/mdm-views.xml" > /dev/null 2>&1 || true
  adb exec-out cat /sdcard/mdm-views.xml | python3 -I -c '
import re, sys
import xml.etree.ElementTree as tree
try:
    views = tree.fromstring(sys.stdin.buffer.read())
except tree.ParseError:  # no file, or half of one
    sys.exit(1)
box = lambda n: list(map(int, re.findall(r"-?\d+", n.get("bounds"))))
nodes = list(views.iter("node"))
fields = [box(n) for n in nodes if n.get("class") == "android.widget.EditText" and n.get("package") == sys.argv[1]]
fields = [b for b in fields if b[3] > b[1]]
if not fields:
    sys.exit(3)
tall = max(box(n)[3] for n in nodes)
print(fields[-1][1] * 1000 // tall, fields[-1][3] * 1000 // tall)' "$PKG"
}
# The field's top is under `$1` thousandths, or its bottom over them.
bar_above() { local top bottom; read -r top bottom < <(bar_at) && [ "$bottom" -lt "$1" ]; }
bar_below() { local top bottom; read -r top bottom < <(bar_at) && [ "$top" -gt "$1" ]; }
bar_gone() { local code=0; bar_at > /dev/null || code=$?; [ "$code" = 3 ]; }
bar_expect() {
  local what=$1
  shift
  wait_for 20 "$@" || { shot failed-bar; fail "the address bar: $what (it is at $(bar_at || echo nowhere))"; }
}
bar_tap() {
  wait_for 20 view_there "$1" || { shot failed-bar; fail "the address bar: no \"$1\" on the screen"; }
  sleep 1
  tap_view "$1" || { shot failed-bar; fail "the address bar: \"$1\" went before it was tapped"; }
  sleep 1
}

# `$1` chosen in the browser's settings, as a person does.
bar_choose() {
  local w h
  read -r w h < <(adb shell wm size | tr -d '\r' | sed -n 's/.*: \([0-9]*\)x\([0-9]*\)$/\1 \2/p' | tail -n 1)
  adb shell am start -n "$PKG/$ACTIVITY" --es "$TEST" "show:browser-settings" > /dev/null
  wait_for 20 view_there "Search engine" || { shot failed-bar; fail "the browser's settings didn't open"; }
  adb shell input swipe $((w / 2)) $((h * 3 / 4)) $((w / 2)) $((h / 4)) 600
  sleep 2
  bar_tap "$1"
  sleep 2
}

# At the top to begin with; at the bottom once chosen, over the keyboard while an address is typed,
# out of the way as the page scrolls down but not while finding in it; on its side, and on a tablet;
# kept when the app is stopped; back at the top when chosen.
bar_journey() {
  local w h
  echo "== the address bar at the bottom"
  read -r w h < <(adb shell wm size | tr -d '\r' | sed -n 's/.*: \([0-9]*\)x\([0-9]*\)$/\1 \2/p' | tail -n 1)
  # The emulator has a keyboard of its own: Android's on the screen too, as on a phone.
  adb shell settings put secure show_ime_with_hard_keyboard 1
  bar_open
  bar_expect "it isn't at the top to begin with" bar_above 250
  bar_choose "At the bottom"
  shot 12-bar-settings
  adb shell am force-stop "$PKG"
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 6
  bar_open
  bar_expect "it isn't at the bottom once chosen, in a new process" bar_below 600
  sleep 6
  shot 12-bar-bottom

  adb shell input swipe $((w / 2)) $((h * 6 / 10)) $((w / 2)) $((h * 2 / 10)) 400
  bar_expect "it stays as the page scrolls down" bar_gone
  shot 12-bar-scrolled
  adb shell input swipe $((w / 2)) $((h * 3 / 10)) $((w / 2)) $((h * 6 / 10)) 400
  bar_expect "it doesn't come back as the page scrolls up" bar_below 600

  bar_tap "10.0.2.2:8090/page?title=Field%20recordings&files=60"
  bar_expect "the keyboard covers it" bar_above 680
  shot 12-bar-typing
  adb shell input keyevent KEYCODE_BACK
  sleep 1
  adb shell input keyevent KEYCODE_BACK
  bar_expect "it isn't back down after the keyboard" bar_below 600

  # Another page in the same tab, its address gone with a scroll: Back brings a page, and the bar.
  bar_tap "10.0.2.2:8090/page?title=Field%20recordings&files=60"
  adb shell input text "$(device_arg "10.0.2.2:8090/page?title=Second&files=60")"
  adb shell input keyevent KEYCODE_ENTER
  wait_for 30 view_there "10.0.2.2:8090/page?title=Second&files=60" || { shot failed-bar; fail "the address bar: the second page didn't open"; }
  sleep 4
  adb shell input swipe $((w / 2)) $((h * 6 / 10)) $((w / 2)) $((h * 2 / 10)) 400
  bar_expect "it stays as the second page scrolls down" bar_gone
  adb shell input keyevent KEYCODE_BACK
  bar_expect "Back to another page doesn't bring it" bar_below 600
  wait_for 20 view_there "10.0.2.2:8090/page?title=Field%20recordings&files=60" || { shot failed-bar; fail "the address bar: it doesn't say the page Back went to"; }

  # A page that scrolls itself can't take the address away.
  bar_open "$BAR_PAGE&selfscroll=1"
  sleep 12
  shot 12-bar-page-scrolls-itself
  bar_at > /dev/null || fail "the address bar: a page that scrolls by itself took it away"
  bar_open
  sleep 6

  bar_tap Menu
  bar_tap "Find in page"
  adb shell input text "Field"
  sleep 2
  shot 12-bar-find
  adb shell input keyevent KEYCODE_BACK
  sleep 1
  adb shell input swipe $((w / 2)) $((h * 5 / 10)) $((w / 2)) $((h * 2 / 10)) 400
  sleep 2
  view_there Next || { shot failed-bar; fail "find in page went away as the page scrolled"; }
  bar_tap Close

  adb shell settings put system accelerometer_rotation 0
  adb shell settings put system user_rotation 1
  sleep 4
  bar_expect "it isn't at the bottom on its side" bar_below 600
  shot 12-bar-landscape
  adb shell settings put system user_rotation 0
  adb shell wm size 1600x2560
  adb shell wm density 320
  sleep 4
  bar_expect "it isn't at the bottom on a tablet" bar_below 600
  shot 12-bar-tablet
  adb shell settings put system user_rotation 1
  sleep 4
  bar_expect "it isn't at the bottom on a tablet's side" bar_below 600
  shot 12-bar-tablet-landscape
  adb shell settings put system user_rotation 0
  adb shell wm size reset
  adb shell wm density reset
  sleep 4

  bar_choose "At the top"
  bar_open
  bar_expect "it isn't at the top again" bar_above 250
  adb shell settings delete secure show_ime_with_hard_keyboard > /dev/null
  adb shell am start -n "$PKG/$ACTIVITY" > /dev/null
  sleep 3
  echo "address bar: at the top by default; at the bottom once chosen, over the keyboard, gone and back with the page, kept after a stop, on its side and on a tablet"
}

# The setting as the app keeps it (`$1`: true or false), the app stopped: for pictures in any language.
bar_seed() {
  adb shell input keyevent KEYCODE_HOME
  sleep 2
  adb shell am force-stop "$PKG"
  adb shell run-as "$PKG" cat shared_prefs/browser.xml > "$OUT/.browser.xml" 2> /dev/null || true
  python3 -I -c '
import sys
import xml.etree.ElementTree as tree
try:
    root = tree.parse(sys.argv[1]).getroot()
except tree.ParseError:  # no settings yet
    root = tree.Element("map")
for n in root.findall("boolean[@name=\"barAtBottom\"]"):
    root.remove(n)
tree.SubElement(root, "boolean", name="barAtBottom", value=sys.argv[2])
tree.ElementTree(root).write(sys.argv[1], encoding="utf-8", xml_declaration=True)' "$OUT/.browser.xml" "$1"
  adb push "$OUT/.browser.xml" /data/local/tmp/mdm-browser.xml > /dev/null
  rm -f "$OUT/.browser.xml"
  adb shell chmod 644 /data/local/tmp/mdm-browser.xml
  adb shell run-as "$PKG" mkdir -p shared_prefs
  adb shell run-as "$PKG" cp /data/local/tmp/mdm-browser.xml shared_prefs/browser.xml
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 8
}
