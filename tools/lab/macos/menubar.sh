# MDM in the menu bar only (Options → General on macOS, #2742; crates/app/src/dockicon.rs), run
# for real by verify.sh, which sources this and calls menubar_checks with the lab server running:
#
# - chosen in Options while MDM runs: the Dock icon goes at once, and the main window keeps its
#   place in front and the keyboard;
# - started so: no Dock icon, the window in front, the keys reach it, a window it opens is in front;
# - minimized, the main window and a progress window leave the screen and the Dock; closed, MDM
#   goes on; starting MDM again brings the main window back in front each time;
# - the menu bar refusing the icon (MDM_TEST_TRAY_RECT=0): the Dock icon is back, the way back.
#
# A policy is macOS's activation policy, asked from outside (mactool policy): "regular" has a Dock
# icon and a place in Cmd+Tab, "accessory" neither. The Dock itself is asked too (System Events),
# where the runner allows it.

# <text> <command...>: PASS when the command holds within 10 s; what it last said else.
holds() {
  local text=$1 i; shift
  for i in $(seq 20); do "$@" && { check PASS "$text"; return 0; }; sleep 0.5; done
  check FAIL "$text ($(mt policy "$PID"); windows: $(mt windows "$PID" | cut -f1,3-7 | tr '\t\n' ' ;'); Dock: $(dock_items))"
  return 1
}
# The Dock's items, by name ("?" where the runner doesn't let us ask).
dock_items() {
  osascript -e 'tell application "System Events" to get name of every UI element of list 1 of process "Dock"' 2>/dev/null || echo "?"
}
in_dock() { dock_items | grep -q "Mister Download Manager"; }
accessory() { mt policy "$PID" | grep -q '^accessory ' && ! in_dock; }
regular() { mt policy "$PID" | grep -q '^regular '; }
# MDM is the active app and <window id> is its frontmost ordinary window.
in_front() { mt policy "$PID" | grep -q ' active' && [ "$(mine | head -1)" = "$1" ]; }
on_screen() { [ -n "$(bounds "$1")" ]; }
off_screen() { ! on_screen "$1"; }

# Cmd+N opens Add URL: the keys reach the window in front. Then Escape closes it.
menubar_keys() { # <when>
  local new
  if new=$(opened mt key 45 cmd); then
    check PASS "menu bar only: $1, the keys reach the main window (Cmd+N)"
    holds "menu bar only: $1, the window it opened is in front" in_front "$new"
    mt key 53; sleep 1
    holds "menu bar only: $1, that window closed on Escape" off_screen "$new"
  else
    check FAIL "menu bar only: $1, the keys reach the main window (Cmd+N opened no window; $(mt policy "$PID"))"
  fi
}

menubar_checks() { # <out folder>
  local out=$1 main_data=$DATA opts prog x y w h top
  mkdir -p "$out"
  DATA="$WORK/data-menubar"
  local dl="$WORK/Downloads-menubar"

  # ---- Chosen in Options while MDM runs.
  mdm_settings "$DATA" "$dl" follow '"show_complete":false'
  if mdm_start "$out/mdm-options.log"; then
    holds "Dock icon: shown by default" regular
    mt activate "$PID" >/dev/null; sleep 1
    if opts=$(opened mdm /show options:general); then
      sleep 2
      read -r x y w h < <(bounds "$opts")
      # The page is 430 by 506 points under macOS's title bar; the list's middle is at 210, 248.
      top=$((y + h - 506))
      mt click "$((x + 210))" "$((top + 248))"; sleep 1.5
      screen "$out/options-list.png"
      # Down twice to the last choice, Enter takes it, and Enter is OK.
      mt key 125; sleep 0.3; mt key 125; sleep 0.3; mt key 36; sleep 1; park
      shoot "$opts" "$out/options-chosen.png"
      mt key 36
      holds "menu bar only: OK closed Options" off_screen "$opts"
      holds "menu bar only: chosen in Options, the Dock icon goes with no restart" accessory
      sleep 1
      holds "menu bar only: the main window kept its place in front" in_front "$MAIN"
      menubar_keys "after the choice"
    else
      check FAIL "menu bar only: Options opened"
    fi
    mdm_exit || check FAIL "menu bar only: /exit quit MDM: $EXIT_SECONDS"
  else
    check FAIL "menu bar only: MDM started to choose it in Options"
  fi
  if grep -q '"menu_bar_only": *true' "$DATA/downloads.json"; then
    check PASS "menu bar only: the choice is saved"
  else
    check FAIL "menu bar only: the choice is saved"
  fi

  # ---- Started so, from what the run above would have saved.
  mdm_settings "$DATA" "$dl" follow '"show_complete":false,"menu_bar_only":true,"hide_dock_on_close":true'
  if mdm_start "$out/mdm-only.log"; then
    holds "menu bar only: started without a Dock icon" accessory
    holds "menu bar only: started with its window in front" in_front "$MAIN"
    screen "$out/started.png"
    menubar_keys "started so"

    # A progress window minimized with macOS's own yellow button: off the screen and the Dock.
    if prog=$(opened mdm /d "$BASE/gen/400M/menubar-400M.bin?rate=500K" /p "$dl" /n); then
      sleep 2
      holds "menu bar only: the progress window is in front" in_front "$prog"
      read -r x y w h < <(bounds "$prog")
      mt click "$((x + 34))" "$((y + 14))"; sleep 2; park
      holds "menu bar only: a minimized progress window leaves the screen" off_screen "$prog"
      dock_items >"$out/dock-progress-minimized.txt"
      if grep -q 'menubar-400M' "$out/dock-progress-minimized.txt"; then
        check FAIL "menu bar only: a minimized progress window isn't in the Dock ($(cat "$out/dock-progress-minimized.txt"))"
      else
        check PASS "menu bar only: a minimized progress window isn't in the Dock ($(cat "$out/dock-progress-minimized.txt"))"
      fi
    else
      check FAIL "menu bar only: the progress window opened"
    fi

    # The main window minimized, then MDM started again.
    mdm /show minimized; sleep 2
    holds "menu bar only: the minimized main window leaves the screen, and the Dock has nothing of MDM's" off_screen "$MAIN"
    holds "menu bar only: minimized, still no Dock icon" accessory
    if grep -rq 'minimized to the notification area' "$DATA"; then
      check PASS "menu bar only: Minimize put the main window in the menu bar"
    else
      check FAIL "menu bar only: Minimize put the main window in the menu bar (not in MDM's log)"
    fi
    mdm
    holds "menu bar only: started again, the minimized window is back in front" in_front "$MAIN"

    # Closed (Cmd+W), then MDM started again.
    mt key 13 cmd; sleep 2
    holds "menu bar only: Cmd+W closed the main window" off_screen "$MAIN"
    if kill -0 "$PID" 2>/dev/null; then
      holds "menu bar only: closed, MDM runs on without a Dock icon" accessory
      mdm
      holds "menu bar only: started again, the closed window is back in front" in_front "$MAIN"
      holds "menu bar only: the window back, still no Dock icon" accessory
      menubar_keys "back from the menu bar"
    else
      check FAIL "menu bar only: closed, MDM runs on"
    fi
    mdm_exit || check FAIL "menu bar only: /exit quit MDM: $EXIT_SECONDS"
  else
    check FAIL "menu bar only: MDM started"
  fi

  # ---- The menu bar has no place for the icon: the Dock has it, and a closed window comes back.
  export MDM_TEST_TRAY_RECT=0
  if mdm_start "$out/mdm-no-icon.log"; then
    holds "menu bar only, no room in the menu bar: the Dock has MDM's icon" regular
    mt activate "$PID" >/dev/null; sleep 1
    mt key 13 cmd; sleep 2
    holds "menu bar only, no room in the menu bar: closed, the Dock still has it" regular
    mdm
    holds "menu bar only, no room in the menu bar: the window is back" on_screen "$MAIN"
    mdm_exit || check FAIL "menu bar only: /exit quit MDM: $EXIT_SECONDS"
  else
    check FAIL "menu bar only, no room in the menu bar: MDM started"
  fi
  unset MDM_TEST_TRAY_RECT

  cp -R "$DATA/logs" "$out/logs" 2>/dev/null
  rm -rf "$dl"
  DATA=$main_data
}
