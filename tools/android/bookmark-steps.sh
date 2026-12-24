# The browser's bookmarks in the emulator (BookmarksUi.kt), for tools/android/smoke.sh and the
# pictures of tools/shots/android.sh, sourced by them after device.sh.
#
# Needs $PKG, $ACTIVITY and $OUT, `fail`, `shot` and `device_arg` of the script, and the lab server.

BOOKMARKS_FILES="$(dirname "${BASH_SOURCE[0]}")/../../android/app/src/test/resources/bookmarks"
# The same three bookmarks as MDM writes them, and as Firefox exported them.
BOOKMARKS_MDM="$BOOKMARKS_FILES/mdm.html"
BOOKMARKS_FIREFOX="$BOOKMARKS_FILES/firefox.html"
BOOKMARKS_LAB=http://10.0.2.2:8090

# `$1` as the app's own bookmarks file, the app stopped.
bookmarks_seed() {
  adb push "$1" /data/local/tmp/mdm-bookmarks.html > /dev/null
  adb shell chmod 644 /data/local/tmp/mdm-bookmarks.html
  adb shell run-as "$PKG" cp /data/local/tmp/mdm-bookmarks.html files/browser-bookmarks.html
}
bookmarks_kept() { adb shell run-as "$PKG" cat files/browser-bookmarks.html; }
bookmarks_have() { bookmarks_kept 2> /dev/null | grep -F "$1" > /dev/null; }

# The page titled `$1` in a new tab of the browser.
bookmarks_page() {
  adb shell am start -n "$PKG/$ACTIVITY" --ez com.misterdownloadmanager.android.OPEN_BROWSER true \
    --es com.misterdownloadmanager.android.BROWSER_URL "$(device_arg "$BOOKMARKS_LAB/page?title=$1")" > /dev/null
}

# The middle of the last view on the screen whose text is `$1`: these pages lie over the browser's
# own, whose covered views uiautomator still lists, before them.
bookmarks_at() {
  adb shell "rm -f /sdcard/mdm-views.xml; uiautomator dump /sdcard/mdm-views.xml" > /dev/null 2>&1 || true
  adb exec-out cat /sdcard/mdm-views.xml | python3 -I -c '
import re, sys
import xml.etree.ElementTree as tree
try:
    views = tree.fromstring(sys.stdin.buffer.read())
except tree.ParseError:  # no file, or half of one
    sys.exit(1)
at = None
for n in views.iter("node"):
    if sys.argv[1] in (n.get("text"), n.get("content-desc")):
        l, t, r, b = map(int, re.findall(r"-?\d+", n.get("bounds")))
        if r > l and b > t:
            at = ((l + r) // 2, (t + b) // 2)
if at is None:
    sys.exit(1)
print(*at)' "$1"
}
bookmarks_touch() {
  local at
  at=$(bookmarks_at "$1") || return 1
  # shellcheck disable=SC2086  # two numbers
  adb shell input tap $at
}
# A view tapped once it is there, or seen.
bookmarks_tap() {
  wait_for "${2:-20}" bookmarks_touch "$1" || { shot failed-bookmarks; fail "bookmarks: no \"$1\" to tap"; }
  sleep 1
}
bookmarks_see() {
  wait_for "${2:-20}" view_there "$1" || { shot failed-bookmarks; fail "bookmarks: \"$1\" isn't shown"; }
}

# As a person has them: a page added from the menu, changed, kept when the app is stopped, opened;
# another browser's file brought in twice; the file written for other browsers; a folder deleted
# only once the question was answered; and nothing offered over a private tab.
bookmarks_journey() {
  local out
  echo "== the browser's bookmarks: a page added, renamed, kept, opened"
  bookmarks_stop_first
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 6
  bookmarks_page Recordings
  sleep 8
  bookmarks_tap Menu
  bookmarks_see "Add bookmark"
  shot 11-bookmarks-page-menu
  bookmarks_tap "Add bookmark"
  shot 11-bookmarks-added
  bookmarks_tap Menu
  bookmarks_tap "Edit bookmark"
  bookmarks_see Address
  bookmarks_tap Recordings
  adb shell input keyevent KEYCODE_MOVE_END
  adb shell input text 2026
  sleep 2
  shot 11-bookmarks-edit-keyboard
  bookmarks_tap Save
  wait_for 10 bookmarks_have ">Recordings2026</A>" || fail "the bookmark's new name wasn't kept"
  bookmarks_have "HREF=\"$BOOKMARKS_LAB/page?title=Recordings\"" || fail "the bookmark's address isn't the page's"
  bookmarks_stop_first
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 6
  bookmarks_page Other
  sleep 8
  bookmarks_tap Menu
  bookmarks_tap Bookmarks
  bookmarks_see Recordings2026
  shot 11-bookmarks-list
  bookmarks_tap Recordings2026
  bookmarks_see "10.0.2.2:8090/page?title=Recordings"
  bookmarks_tap Menu
  bookmarks_see "Edit bookmark"
  bookmarks_tap Bookmarks

  echo "-- Firefox's file brought in, twice"
  adb push "$BOOKMARKS_FIREFOX" /sdcard/Download/bookmarks-firefox.html > /dev/null
  bookmarks_tap More
  bookmarks_tap "Import from a file"
  bookmarks_tap bookmarks-firefox.html 40
  bookmarks_see "Bookmarks added: 3" 30
  shot 11-bookmarks-imported
  bookmarks_tap OK
  bookmarks_see "Plain page"
  shot 11-bookmarks-list-imported
  bookmarks_tap More
  bookmarks_tap "Import from a file"
  bookmarks_tap bookmarks-firefox.html 40
  wait_for 30 bookmarks_said "Already in your bookmarks: 3" || { shot failed-bookmarks; fail "the same file brought its bookmarks in again"; }
  bookmarks_tap OK

  echo "-- written for other browsers"
  bookmarks_tap More
  bookmarks_tap "Export to a file"
  wait_for 40 bookmarks_save_button || { shot failed-bookmarks; fail "Android's Save page didn't open"; }
  bookmarks_touch SAVE || bookmarks_touch Save || fail "Android's Save page has no Save"
  bookmarks_see "Bookmarks in the file: 4" 30
  shot 11-bookmarks-exported
  out=$(adb shell "ls /sdcard/Download/bookmarks-2*.html" | tr -d '\r' | head -n 1)
  [ -n "$out" ] || fail "no exported file in Downloads"
  cmp <(adb shell cat "$out") <(bookmarks_kept) || fail "the exported file isn't the bookmarks MDM has"
  bookmarks_tap OK

  echo "-- a folder goes only once the question is answered"
  bookmarks_tap "More: Reading & <notes>"
  bookmarks_tap Delete
  bookmarks_see "Everything in it is deleted too. Bookmarks: 2"
  shot 11-bookmarks-delete
  bookmarks_tap Cancel
  bookmarks_have "Reading &amp; &lt;notes&gt;" || fail "Cancel deleted the folder"
  bookmarks_tap "More: Reading & <notes>"
  bookmarks_tap Delete
  bookmarks_tap Delete
  bookmarks_gone() { ! bookmarks_have "Reading &amp; &lt;notes&gt;"; }
  wait_for 10 bookmarks_gone || fail "the folder is still there after Delete"
  bookmarks_have ">Plain page</A>" || fail "Delete took more than the folder"
  adb shell input keyevent KEYCODE_BACK
  sleep 2

  echo "-- nothing of a private tab"
  bookmarks_tap Menu
  bookmarks_tap "New private tab"
  adb shell input text "10.0.2.2:8090/clicknload"
  adb shell input keyevent KEYCODE_ENTER
  bookmarks_see "Click'n'Load, fetch" 60
  bookmarks_tap Menu
  bookmarks_see Bookmarks
  view_there Share || fail "the private tab's menu isn't that of a page"
  if view_there "Add bookmark" || view_there "Edit bookmark"; then fail "a private tab's page is offered as a bookmark"; fi
  shot 11-bookmarks-private-menu
  adb shell input keyevent KEYCODE_BACK
  sleep 1
  bookmarks_tap "Close private tabs"

  echo "-- MDM's own file damaged: said, kept, and gone only when asked"
  local warning="Your bookmarks couldn't be read, so the list started again. The old file is kept: tap here to export or delete it."
  printf 'not bookmarks' > "$OUT/.damaged.html"
  bookmarks_stop_first
  bookmarks_seed "$OUT/.damaged.html"
  rm -f "$OUT/.damaged.html"
  # Twice: the second start has a list of its own, and says it still.
  for _ in 1 2; do
    bookmarks_stop_first
    adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
    sleep 6
    bookmarks_page Other
    sleep 8
    bookmarks_tap Menu
    bookmarks_tap Bookmarks
    bookmarks_see "$warning"
  done
  shot 11-bookmarks-damaged
  bookmarks_tap "$warning"
  bookmarks_tap "Delete the old file"
  bookmarks_tap Delete
  bookmarks_unsaid() { ! view_there "$1" && view_there "Find in bookmarks"; }
  wait_for 10 bookmarks_unsaid "$warning" || { shot failed-bookmarks; fail "the damaged file is still said to be there"; }
  adb shell rm -f /sdcard/Download/bookmarks-firefox.html "$out"
  adb shell am start -n "$PKG/$ACTIVITY" > /dev/null
  sleep 3
  echo "bookmarks: added, renamed, kept after a stop, opened; Firefox's file in once; the export is MDM's own list; asked before a folder went"
}

# A line of the sheet on the screen (its text has several).
bookmarks_said() {
  adb shell "rm -f /sdcard/mdm-views.xml; uiautomator dump /sdcard/mdm-views.xml" > /dev/null 2>&1 || true
  adb exec-out cat /sdcard/mdm-views.xml | grep -F "$1" > /dev/null
}

# Android's Save page: its button, in capitals or not by Android's version.
bookmarks_save_button() { view_there SAVE || view_there Save; }

# Bookmarks to look at, in language `$1`: folders, names that are long, a script's other direction.
bookmarks_demo() {
  local work music long
  case "$1" in
    de) work=Arbeit music="Musik und Hörspiele" long="Donaudampfschifffahrtsgesellschaft: Geschichte, Schiffe und Fahrpläne der ältesten Reederei auf der Donau" ;;
    ar) work=العمل music="موسيقى وكتب صوتية" long="تاريخ الملاحة في نهر النيل والسفن التي عبرته منذ أقدم العصور حتى يومنا هذا، مع خرائط وجداول" ;;
    *) work=Work music="Music and audio books" long="A history of river shipping, its ships and its timetables, from the first steamers to the present day" ;;
  esac
  cat > "$OUT/.bookmarks.html" <<END
<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
<DT><H3>$work</H3><DL><p>
<DT><A HREF="https://doc.rust-lang.org/book/">The Rust Programming Language</A>
<DT><A HREF="https://en.wikipedia.org/wiki/Download_manager">Download manager - Wikipedia</A>
</DL><p>
<DT><H3>$music</H3><DL><p>
<DT><A HREF="https://librivox.org/">LibriVox</A>
</DL><p>
<DT><A HREF="https://www.wikipedia.org/">Wikipedia</A>
<DT><A HREF="https://www.example.org/history/river">$long</A>
<DT><A HREF="https://archive.org/details/movies">Internet Archive: Moving Image Archive</A>
</DL><p>
END
  bookmarks_stop_first
  bookmarks_seed "$OUT/.bookmarks.html"
  rm -f "$OUT/.bookmarks.html"
  adb shell am start -W -n "$PKG/$ACTIVITY" > /dev/null
  sleep 8
}
# The home screen first, so that Android has no screen of the app to take away with the process.
bookmarks_stop_first() {
  adb shell input keyevent KEYCODE_HOME
  sleep 3
  adb shell am force-stop "$PKG"
}
