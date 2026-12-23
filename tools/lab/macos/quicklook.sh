# Quick Look (crates/app/src/quicklook.rs), checked with real keys and the system's real panel:
# sourced by verify.sh, with the lab server running. MDM's log says which file the panel itself
# names as its current one ("Quick Look: shows", from currentPreviewItem) and when it closed.
# Pictures: <out>/quicklook-*.png, <out>/shortcuts*.png. The log also has each Space, what it was
# taken for and what the disk said (debug), and is kept (<out>/logs-quicklook) whatever the checks found.
QL_LOG="warn,mdm_app=info,mdm_app::quicklook=debug,mdm_app::unix::quick_look=debug"
SPACE=49; ESC=53; HOME_KEY=115; DOWN=125

ql_main() {
  local DATA="$WORK/ql-data" DL="$WORK/ql-Downloads" first second
  mdm_settings "$DATA" "$DL" follow '"show_complete":false'
  MDM_LOG="$QL_LOG" mdm_start "$OUT/mdm-stdout-ql.log" || { check FAIL "Quick Look: MDM started"; return; }
  # A space and letters of other alphabets in the names.
  mdm /d "$BASE/gen/4K/%C3%9Cbersicht%20%E6%97%A5%E6%9C%AC%201.txt" /p "$DL" /n
  first=$(ql_file '*1.txt') || { check FAIL "Quick Look: the first file downloaded"; mdm_exit; return; }
  mdm /d "$BASE/gen/4K/Notes%20%D8%B9%D8%B1%D8%A8%D9%8A%202.txt" /p "$DL" /n
  second=$(ql_file '*2.txt') || { check FAIL "Quick Look: the second file downloaded"; mdm_exit; return; }
  # Something to read in the pictures, in the lab server's bytes' place.
  printf 'The first file\n\nOpened with Space from the download list.\n' >"$first"
  printf 'The second file\n\nReached with an arrow key.\n' >"$second"
  sleep 2; park

  ql_key "$HOME_KEY"; ql_key "$SPACE"
  local shown other
  shown=$(ql_shows 1)
  case "$shown" in
    "$(nfc "$first")") other=$second ;;
    "$(nfc "$second")") other=$first ;;
    *) check FAIL "Quick Look: Space opened the panel for the selected file (it says: '$shown')"
       grep -rh 'Quick Look' "$DATA/logs" | tail -5; mt windows "$PID" >"$OUT/quicklook-windows.txt"
       screen "$OUT/quicklook-fail.png"; mdm_exit; return ;;
  esac
  check PASS "Quick Look: Space opened the system's panel, whose current file is $(basename "$shown")"
  sleep 1.5; screen "$OUT/quicklook-light.png"; mt windows "$PID" >"$OUT/quicklook-windows.txt"

  ql_key "$DOWN"
  ql_is "$(ql_shows 2)" "$(nfc "$other")" "Down, in the panel, took it to the next file"
  sleep 1; screen "$OUT/quicklook-next.png"
  ql_key "$SPACE"
  ql_is "$(ql_closed 1)" yes "Space closed it"
  ql_key "$SPACE"
  ql_is "$(ql_shows 3)" "$(nfc "$other")" "Space again opened the same row's file: the list has its keys back"
  ql_key "$ESC"
  ql_is "$(ql_closed 2)" yes "Esc closed it"
  ql_is "$([ -n "$(bounds "$MAIN")" ] && echo yes)" yes "the main window is still there after Esc"

  # Held down: opened once, not closed and opened by the key's repeats.
  mt activate "$PID" >/dev/null; sleep 0.3; mt hold "$SPACE" 12; sleep 1.5
  ql_is "$(ql_count 'Quick Look: shows') opened, $(ql_count 'Quick Look: closed') closed" "4 opened, 2 closed" "a held Space opened it once"
  # The panel still knows a Space after a held one.
  ql_key "$SPACE"
  ql_is "$(ql_closed 3)" yes "the next Space closed it"
  ql_key "$SPACE"
  ql_is "$(ql_shows 5)" "$(nfc "$other")" "and the one after opened it again"
  # Its file deleted while it shows.
  ql_is "$(ql_count 'Quick Look: closed')" 3 "it is still open before its file is deleted"
  rm -f "$other"
  ql_is "$(ql_closed 4)" yes "it closed after its file was deleted"
  ql_key "$SPACE"; sleep 2
  ql_is "$(ql_count 'Quick Look: shows')" 5 "Space on the deleted file opened nothing"

  # Dark, and the keys' list in Help.
  appearance dark
  ql_key "$HOME_KEY"; ql_key "$SPACE"
  [ "$(ql_count 'Quick Look: shows')" = 5 ] && { sleep 1; ql_key "$DOWN"; ql_key "$SPACE"; }
  ql_is "$(ql_shows 6)" "$(nfc "$shown")" "the other file opened, in dark"
  sleep 1.5; screen "$OUT/quicklook-dark.png"
  ql_is "$(ql_darker "$OUT/quicklook-dark.png" "$OUT/quicklook-light.png")" yes "the panel and MDM behind it are dark"
  ql_key "$ESC"; ql_closed 5 >/dev/null
  ql_keys shortcuts-dark
  appearance light
  ql_keys shortcuts

  # From the deleted file's row, Home and Space sent at once, as a slow Mac meets them: the Space
  # is for the row Home went to. The log says whether they were drawn in one frame ("moved").
  local n closed one
  n=$(ql_count 'Quick Look: shows'); closed=$(ql_count 'Quick Look: closed')
  ql_key "$DOWN"
  mt activate "$PID" >/dev/null; sleep 0.4; mt keys "$HOME_KEY" "$SPACE"
  ql_is "$(ql_shows $((n + 1)))" "$(nfc "$shown")" "Home and Space at once opened the first row's file"
  one=no; [ "$(ql_count 'key: Space.*moved: true')" -ge 1 ] && one=yes
  log "Quick Look: Home and Space at once, drawn in one frame: $one"
  ql_key "$ESC"; ql_closed $((closed + 1)) >/dev/null
  if mdm_exit; then check PASS "Quick Look: /exit quit MDM in $EXIT_SECONDS s after it"; else check FAIL "Quick Look: /exit quit MDM: $EXIT_SECONDS"; fi
}

# The keys' list in a long language and in one from right to left.
ql_languages() {
  local DATA lang
  for lang in de ar; do
    DATA="$WORK/ql-data-$lang"
    mdm_settings "$DATA" "$WORK/ql-Downloads" follow "\"language\":\"$lang\""
    mdm_start "$OUT/mdm-stdout-ql-$lang.log" || { check FAIL "Quick Look: MDM started in $lang"; continue; }
    ql_keys "shortcuts-$lang"
    mdm_exit || check FAIL "Quick Look: /exit quit MDM in $lang: $EXIT_SECONDS"
  done
}

# Help, Keyboard shortcuts: its picture, <out>/<name>.png, and the window closed again.
ql_keys() {
  local keys
  if keys=$(opened mdm /show shortcuts); then
    sleep 2; park; shoot "$keys" "$OUT/$1.png"; escape
  else
    check FAIL "Quick Look: the keys' list opened ($1)"
  fi
}
# yes when picture <1> has less than half the light of picture <2>.
ql_darker() {
  local f
  for f in "$1" "$2"; do sips -s format bmp "$f" --out "$WORK/light-$(basename "$f").bmp" >/dev/null 2>&1 || { echo "no picture"; return; }; done
  python3 -c 'import sys
def light(f):
    b = open(f, "rb").read()
    # One colour of every 97th pixel (never its opacity).
    px = b[int.from_bytes(b[10:14], "little"):][::97 * (b[28] // 8)]
    return sum(px) / len(px)
a, b = map(light, sys.argv[1:])
print("yes" if a * 2 < b else f"no: {a:.0f} and {b:.0f} of 255")' "$WORK/light-$(basename "$1").bmp" "$WORK/light-$(basename "$2").bmp"
}

# A key for the window in front of MDM's (the panel, while it is open).
ql_key() { mt activate "$PID" >/dev/null; sleep 0.4; mt key "$1"; sleep 0.8; }
ql_count() { cat "$DATA"/logs/* 2>/dev/null | grep -c "$1"; }
# A finished download under $DL by its name's pattern, within 30 s.
ql_file() {
  local f
  for _ in $(seq 60); do
    f=$(find "$DL" -name "$1" 2>/dev/null | head -1)
    [ -n "$f" ] && { echo "$f"; return 0; }
    sleep 0.5
  done
  return 1
}
# One spelling of accented letters (macOS's paths may have them in two parts).
nfc() { python3 -c 'import sys, unicodedata; print(unicodedata.normalize("NFC", sys.argv[1]))' "$1"; }
# The file of the panel's <n>th "shows" line, within 10 s; empty when there is none.
ql_shows() {
  for _ in $(seq 20); do
    [ "$(ql_count 'Quick Look: shows')" -ge "$1" ] && break
    sleep 0.5
  done
  nfc "$(cat "$DATA"/logs/* 2>/dev/null | grep 'Quick Look: shows' | sed -n "$1p" | sed -e 's/.*Quick Look: shows "//' -e 's/"$//')"
}
ql_closed() { # yes once it closed <n> times, within 10 s
  for _ in $(seq 20); do
    [ "$(ql_count 'Quick Look: closed')" -ge "$1" ] && { echo yes; return; }
    sleep 0.5
  done
  echo no
}
ql_is() { # <what was seen> <what should be> <text>
  if [ "$1" = "$2" ]; then check PASS "Quick Look: $3"; else check FAIL "Quick Look: $3 (seen: '$1', not '$2')"; fi
}

ql_main
ql_languages
mkdir -p "$OUT/logs-quicklook"; cp -R "$WORK/ql-data/logs/." "$OUT/logs-quicklook/" 2>/dev/null
