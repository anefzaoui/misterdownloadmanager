# MDM's windows on macOS, checked with real clicks (area issue #2735): sourced by verify.sh, with
# the lab server running. A menu opened at the window's bottom stays on the screen; an open menu
# goes when another app comes in front; a dialog stays above the main window; a drawn title bar
# has its buttons on the left, and they work; a theme's square corners are square, and the window
# still resizes from its corner. Pictures: <out>/windows-*.png.

# MDM's menus on the screen (windows of its own at the floating level): "x y w h" a line.
wn_menus() { mt windows "$PID" | awk -F'\t' '$3 == 3 {print $4, $5, $6, $7}'; }
wn_is() { # <what was found> <what should be> <text>
  if [ "$1" = "$2" ]; then check PASS "windows: $3"; else check FAIL "windows: $3 (found: '$1', not '$2')"; fi
}
# Which of two of MDM's windows is in front ("mt windows" lists them front to back).
wn_front() { mt windows "$PID" | awk -F'\t' -v a="$1" -v b="$2" '$1 == a {print "first"; exit} $1 == b {print "second"; exit}'; }
wn_front_app() { mt activate "$PID" >/dev/null; sleep 1; }

wn_menus_check() {
  local x y w h l t r b wx wy ww wh other
  read -r x y w h < <(bounds "$MAIN")
  read -r wx wy ww wh < <(mt work)
  log "main window $x,$y ${w}x$h; the screen's work area $wx,$wy ${ww}x$wh"
  wn_front_app
  # A right click near the list's bottom: the whole menu inside the screen's work area.
  mt click "$((x + w / 2))" "$((y + h - 75))" right; sleep 1.5
  screen "$OUT/windows-menu-bottom.png"
  read -r l t r b < <(wn_menus | head -1)
  if [ -z "${b:-}" ]; then
    check FAIL "windows: a right click near the bottom opened a menu"
  elif [ "$((t + b))" -le "$((wy + wh))" ] && [ "$t" -ge "$wy" ]; then
    check PASS "windows: the menu opened near the bottom is all on the screen ($t to $((t + b)), the screen to $((wy + wh)))"
  else
    check FAIL "windows: the menu opened near the bottom leaves the screen ($t to $((t + b)), the screen to $((wy + wh)))"
  fi
  mt key 53; sleep 1

  # The Downloads menu, opened with a click on its title, then another app in front: first
  # Finder, beside MDM's window, then an app whose window covers it.
  for other in Finder covering Cmd+Tab; do
    wn_front_app
    mt click "$((x + 110))" "$((y + 28 + 10))"; park; sleep 1.5
    wn_is "$(wn_menus | wc -l | tr -d ' ')" 1 "the Downloads menu opened (before $other)"
    case $other in
      Finder) mt activate "$(pgrep -x Finder | head -1)" >/dev/null ;;
      covering) mt cover 6 & ;;
      Cmd+Tab) mt key 48 cmd ;;
    esac
    sleep 3
    screen "$OUT/windows-menu-$other.png"
    wn_is "$(wn_menus | wc -l | tr -d ' ')" 0 "the menu went when another app came in front ($other)"
    grep -rh 'menu menu-' "$DATA/logs" | tail -4 | sed 's/^/    /'
    sleep 4
    wn_front_app
    [ -n "$(wn_menus)" ] && { mt key 53; sleep 1; }
  done
}

wn_dialog_check() {
  local about x y w h
  wn_front_app
  about=$(opened mdm /show about) || { check FAIL "windows: About opened"; return; }
  sleep 2
  read -r x y w h < <(bounds "$MAIN")
  # The main window's status bar, away from the dialog in its middle.
  mt click "$((x + 60))" "$((y + h - 12))"; sleep 1.5
  screen "$OUT/windows-dialog.png"
  mt windows "$PID" >"$OUT/windows-dialog.txt"
  wn_is "$(wn_front "$about" "$MAIN")" first "a dialog stays above the main window when that is clicked"
  # The main window has the keys: Cmd+N opens Add URL from it.
  local add
  if add=$(opened mt key 45 cmd); then
    check PASS "windows: the clicked main window takes the keys with a dialog above it"
    mt click "$(bounds "$add" | awk '{print $1 + $3 / 2}')" "$(bounds "$add" | awk '{print $2 + 12}')"; sleep 0.5; mt key 53; sleep 1
  else
    check FAIL "windows: the clicked main window takes the keys with a dialog above it"
  fi
  # Another app in front, then MDM's main window clicked: the dialog comes with it.
  mt cover 3 & sleep 5
  wn_front_app
  wn_is "$(wn_front "$about" "$MAIN")" first "it is still above it after another app was in front"
  mt click "$(bounds "$about" | awk '{print $1 + $3 / 2}')" "$(bounds "$about" | awk '{print $2 + 12}')"; sleep 0.5; mt key 53; sleep 1
  wn_is "$(bounds "$about")" "" "Esc closed the dialog"
}

# Scratch only: the cost of asking for the windows' order, with many windows open.
wn_cost() {
  local x y w h i
  for i in options about find columns scheduler addurl statistics video-page rss extension; do mdm /show "$i"; sleep 1; done
  sleep 1; mt windows "$PID" >"$OUT/windows-many.txt"
  read -r x y w h < <(bounds "$MAIN")
  for i in 1 2 3 4 5; do mt click "$((x + 60))" "$((y + h - 12))"; sleep 1; done
  screen "$OUT/windows-many.png"
  log "$(awk -F'\t' '$3 == 0' "$OUT/windows-many.txt" | wc -l) windows; main is number $(mt windows "$PID" | awk -F'\t' '$3 == 0' | awk -F'\t' -v m="$MAIN" '$1 == m {print NR}') from the front"
  grep -rh 'order asked' "$DATA/logs" | sed 's/.*order asked/  order asked/' | sort | uniq -c | sort -k5 -n | tail -40
}

wn_title_bars() {
  local t x y w h x2 y2 w2 h2 px
  for t in luna metro aqua; do
    mdm /show "theme:$t"; sleep 2.5; wn_front_app; park; sleep 0.5
    shoot "$MAIN" "$OUT/windows-$t.png"
    px=$(sips -g pixelHeight "$OUT/windows-$t.png" | awk '/pixelHeight/ {print $2}')
    # The bottom left corner's own pixel: seen (alpha 255) where the theme's corner is square.
    wn_is "$(mt pixel "$OUT/windows-$t.png" 0 "$((px - 1))" | awk '{print $4}')" 255 "$t: the bottom left corner is square"
  done
  # Aqua is on: the buttons from the left are Close, Minimize, Maximize, 23 points each, 8 in.
  read -r x y w h < <(bounds "$MAIN")
  mt click "$((x + 65))" "$((y + 16))"; sleep 2.5
  read -r x2 y2 w2 h2 < <(bounds "$MAIN")
  if [ "${w2:-0}" -gt "$w" ]; then
    check PASS "windows: aqua's third button from the left zoomed the window (${w}x$h, then ${w2}x$h2)"
    mt click "$((x2 + 65))" "$((y2 + 16))"; sleep 2.5
  else
    check FAIL "windows: aqua's third button from the left zoomed the window (${w}x$h, then ${w2:-?}x${h2:-?})"
  fi
  read -r x2 y2 w2 h2 < <(bounds "$MAIN")
  wn_is "${w2:-?}x${h2:-?}" "${w}x$h" "and it is back at its size"
  # Resized from its bottom right corner by AppKit.
  if [ -n "${h2:-}" ]; then
    mt drag "$((x2 + w2 - 1))" "$((y2 + h2 - 1))" "$((x2 + w2 - 81))" "$((y2 + h2 - 61))"; sleep 1.5
    read -r x y w h < <(bounds "$MAIN")
    if [ "$((w2 - w))" -ge 60 ] && [ "$((h2 - h))" -ge 40 ]; then
      check PASS "windows: the window resizes from its corner (${w2}x$h2, then ${w}x$h)"
    else
      check FAIL "windows: the window resizes from its corner (${w2}x$h2, then ${w}x$h)"
    fi
    # Moved by its bar.
    mt drag "$((x + w / 2))" "$((y + 16))" "$((x + w / 2 + 40))" "$((y - 24))"; sleep 1.5
    read -r x2 y2 w2 h2 < <(bounds "$MAIN")
    # A drag begins some points after the press.
    if [ "$((x2 - x))" -ge 20 ] && [ "$((y - y2))" -ge 15 ] && [ "${w2}x$h2" = "${w}x$h" ]; then
      check PASS "windows: the window moves by its bar ($((x2 - x)),$((y2 - y)))"
    else
      check FAIL "windows: the window moves by its bar ($((x2 - x)),$((y2 - y)) ${w2}x$h2, was ${w}x$h)"
    fi
  fi
  # macOS's own bar back, and the drawn one again: the same outline.
  mdm /show theme:classic; sleep 2.5
  read -r x y w h < <(bounds "$MAIN")
  mdm /show theme:aqua; sleep 2.5
  read -r x2 y2 w2 h2 < <(bounds "$MAIN")
  log "classic: $x,$y ${w}x$h; aqua again: $x2,$y2 ${w2}x$h2"
  wn_is "$x2,$y2" "$x,$y" "the window stays in its place from macOS's title bar to a drawn one"
  # Minimize, the second from the left.
  mt click "$((x2 + 42))" "$((y2 + 16))"; sleep 2.5
  wn_is "$(bounds "$MAIN")" "" "aqua's second button from the left minimized the window"
  # A drawn window hides and comes back by MDM's own ways, as a titled one does.
  mdm; sleep 3
  wn_is "$([ -n "$(mine)" ] && echo yes)" yes "MDM started again brought the window back"
}

wn_main() {
  local DATA="$WORK/wn-data" DL="$WORK/wn-Downloads" i
  mdm_settings "$DATA" "$DL" light '"show_complete":false,"show_progress":false,"window":[30,320,940,640]'
  mdm_start "$OUT/mdm-stdout-windows.log" || { check FAIL "windows: MDM started"; return; }
  for i in $(seq 24); do mdm /d "$BASE/gen/4K/file-$i.txt" /p "$DL" /n; done
  sleep 3; park
  shoot "$MAIN" "$OUT/windows-main.png"
  wn_menus_check
  wn_dialog_check
  wn_title_bars
  wn_cost
  if mdm_exit; then check PASS "windows: /exit quit MDM in $EXIT_SECONDS s"; else check FAIL "windows: /exit quit MDM: $EXIT_SECONDS"; fi
  cp -R "$DATA/logs" "$OUT/logs-windows" 2>/dev/null
  rm -rf "$DL"
}

# Scratch only: the main window without NSWindowStyleMaskTitled, in Luna.
wn_borderless() {
  local DATA="$WORK/wb-data" DL="$WORK/wb-Downloads" x y w h x2 y2 w2 h2 px
  mdm_settings "$DATA" "$DL" light '"window":[30,100,940,640]'
  export MDM_SCRATCH_BORDERLESS=1
  mdm_start "$OUT/mdm-stdout-borderless.log" || { check FAIL "borderless: MDM started"; unset MDM_SCRATCH_BORDERLESS; return; }
  unset MDM_SCRATCH_BORDERLESS
  mdm /show theme:luna; sleep 2.5; wn_front_app; park; sleep 0.5
  mt windows "$PID" >"$OUT/borderless-windows.txt"
  shoot "$MAIN" "$OUT/borderless-luna.png"; screen "$OUT/borderless-screen.png"
  px=$(sips -g pixelHeight "$OUT/borderless-luna.png" | awk '/pixelHeight/ {print $2}')
  wn_is "$(mt pixel "$OUT/borderless-luna.png" 0 "$((px - 1))" | awk '{print $4}')" 255 "borderless: the bottom left corner is square"
  read -r x y w h < <(bounds "$MAIN")
  mt drag "$((x + w - 1))" "$((y + h - 1))" "$((x + w - 81))" "$((y + h - 61))"; sleep 1.5
  read -r x2 y2 w2 h2 < <(bounds "$MAIN")
  log "borderless, dragged by the corner: ${w}x$h, then ${w2:-?}x${h2:-?}"
  mt drag "$((x2 + w2 - 1))" "$((y2 + h2 / 2))" "$((x2 + w2 + 59))" "$((y2 + h2 / 2))"; sleep 1.5
  read -r x y w h < <(bounds "$MAIN")
  log "borderless, dragged by the right edge: ${w:-?}x${h:-?}"
  mt click "$((x + w / 2))" "$((y + 16))"; mt click "$((x + w / 2))" "$((y + 16))"; sleep 2
  read -r x2 y2 w2 h2 < <(bounds "$MAIN")
  log "borderless, after a click on its bar twice: $x2,$y2 ${w2:-?}x${h2:-?}"
  mt click "$((x2 + w2 - 40))" "$((y2 + 16))"; sleep 2.5
  read -r x y w h < <(bounds "$MAIN")
  log "borderless, zoomed by its button: ${x:-?},${y:-?} ${w:-?}x${h:-?}"
  screen "$OUT/borderless-zoomed.png"
  mt key 45 cmd; sleep 2; mt windows "$PID" >"$OUT/borderless-keys.txt"; screen "$OUT/borderless-keys.png"
  mdm_exit || check FAIL "borderless: /exit quit MDM: $EXIT_SECONDS"
  cp -R "$DATA/logs" "$OUT/logs-borderless" 2>/dev/null
}

wn_main
wn_borderless
