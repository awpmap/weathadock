#!/bin/bash
# Installs the disk image on a Mac runner the way a person would, starts the app and checks what
# the menu bar shows. Screenshots go into the folder SHOTS, or without one into the log as base64,
# between SHOT-<name>-BEGIN and -END.
set -u
dmg=$1
dir="$HOME/Library/Application Support/app.weathadock.desktop"
log=/tmp/weathadock.log
swiftc -o /tmp/menubar "$(dirname "$0")/menubar.swift" || exit 1

shot() { # name, [menu bar only], [a capture taken before]
  if [ -n "${3:-}" ]; then cp "$3" /tmp/s.png; else screencapture -x /tmp/s.png; fi
  local w; w=$(sips -g pixelWidth /tmp/s.png | awk '/pixelWidth/ {print $2}')
  if [ "${2:-}" = bar ]; then sips -c 60 1000 --cropOffset 1 $((w - 1000)) /tmp/s.png --out /tmp/c.png >/dev/null
  else sips -s format jpeg -s formatOptions 80 /tmp/s.png --out /tmp/c.png >/dev/null; fi
  if [ -n "${SHOTS:-}" ]; then mkdir -p "$SHOTS"; cp /tmp/c.png "$SHOTS/$1.$([ "${2:-}" = bar ] && echo png || echo jpg)"; return; fi
  echo "SHOT-$1-BEGIN"; base64 -i /tmp/c.png | fold -w 4000; echo "SHOT-$1-END"
}
fail() { echo "::error::$1"; shot failure; cat "$log" 2>/dev/null; cat "$dir/crash.log" 2>/dev/null; exit 1; }
stop() { pkill -x WeathaDock; sleep 2; }
start() { open --env WEATHADOCK_LOG=$log /Applications/WeathaDock.app; }
settings() { mkdir -p "$dir"; echo "$1" > "$dir/settings.json"; }
memory() { # the app, and the web processes that belong to it (this runner has no others)
  echo "MEMORY $1: $(ps -axo pid=,comm= | grep -E 'MacOS/WeathaDock|WebKit\.(WebContent|GPU|Networking)' | while read -r pid comm; do echo "$(basename "$comm") $(footprint "$pid" 2>/dev/null | awk '/phys_footprint:/ {print $2 $3; exit}')"; done | tr '\n' ' ')"
}
one='{"zip":"60601","city":"Chicago","state":"IL","lat":41.8858,"lon":-87.6181}'
two='{"zip":"80202","city":"Denver","state":"CO","lat":39.7516,"lon":-104.9977}'

# The play button and the sound item, as on a Mac that plays music.
defaults -currentHost write com.apple.controlcenter NowPlaying -int 18
defaults -currentHost write com.apple.controlcenter Sound -int 18
killall ControlCenter; sleep 5

# The disk image: its window, then the app opened straight from it moves itself to Applications.
hdiutil attach "$dmg" -noautoopen >/dev/null || fail "The disk image does not open."
open /Volumes/WeathaDock; sleep 4; shot dmg
osascript -e 'tell application "Finder" to close every window' >/dev/null 2>&1
open --env WEATHADOCK_LOG=$log /Volumes/WeathaDock/WeathaDock.app; sleep 10
[ -d /Applications/WeathaDock.app ] || fail "The app did not move to Applications."
pgrep -lf /Applications/WeathaDock.app/Contents/MacOS/WeathaDock || fail "The app is not running from Applications."
hdiutil detach /Volumes/WeathaDock -force >/dev/null
shot setup
# The first start, as a person goes through it.
if osascript -e 'tell application "System Events" to keystroke "60601"' -e 'delay 4'; then
  shot setup-zip
  osascript -e 'tell application "System Events" to key code 36'; sleep 8
  shot setup-done
  grep -q '"60601"' "$dir/settings.json" || fail "The setup did not save the place."
fi

# Two places that take turns.
stop; settings "{\"locations\":[$one,$two],\"activeZip\":\"60601\",\"rotate\":[\"60601\",\"80202\"],\"launchAtLogin\":true}"
start; sleep 25
shot turn1 bar; first=$(/tmp/menubar) || fail "The weather is not left of the play button: $first"
sleep 10
shot turn2 bar; second=$(/tmp/menubar) || fail "The weather moved away from the play button: $second"
echo "MENU BAR $first"; echo "MENU BAR $second"
[ "$first" = "$second" ] || fail "The item changed its place or width between turns."
grep -q '"Chicago' $log && grep -q '"Denver' $log || fail "The two places did not take turns."
grep -Eq 'menu bar: [1-9] hours' $log || fail "The upcoming hours are missing."
shot notification
ls ~/Library/LaunchAgents; plutil -p ~/Library/LaunchAgents/WeathaDock.plist
memory "menu bar only"
t0=$(ps -o time= -p "$(pgrep -x WeathaDock)"); sleep 20; echo "PROCESSOR time over 20 s: $t0 -> $(ps -o time= -p "$(pgrep -x WeathaDock)")"
/tmp/menubar menu; sleep 2; shot menu
osascript -e 'tell application "System Events" to key code 53'; sleep 1
# A click opens the quick look, a second one closes it, and Return leads on to the full window.
/tmp/menubar click; sleep 5; shot quick; memory "quick look open"
grep 'quick look:' $log || fail "A click on the weather did not open the quick look."
/tmp/menubar click; sleep 2; shot quick-closed
/tmp/menubar click; sleep 3
[ "$(grep -c 'quick look: open' $log)" = 2 ] && [ "$(grep -c 'quick look: closed' $log)" = 1 ] || { grep 'quick look' $log; fail "A second click did not close the quick look, or a third did not open it."; }
osascript -e 'tell application "System Events" to key code 36'; sleep 8; shot window
memory "window open"
# Command-Q closes the window and leaves the weather where it is.
if osascript -e 'tell application "System Events" to keystroke "," using command down' -e 'delay 2'; then
  shot settings
  osascript -e 'tell application "System Events" to keystroke "q" using command down'; sleep 6
  pgrep -x WeathaDock >/dev/null || fail "Command-Q ended the app."
  grep -q detailBounds "$dir/settings.json" || fail "Command-Q did not close the window: a click did not bring it to the front."
  shot closed; memory "window closed again"
fi
stop

# One place.
settings "{\"locations\":[$one],\"activeZip\":\"60601\",\"launchAtLogin\":false}"
start; sleep 15; shot single bar
/tmp/menubar || fail "The weather is not left of the play button."
# Menus that need the room: hours go, the weather stays. Then all the hours come back.
crowd=/tmp/Crowd.app/Contents; mkdir -p $crowd/MacOS
swiftc -o $crowd/MacOS/Crowd "$(dirname "$0")/crowd.swift" || exit 1
plutil -create xml1 $crowd/Info.plist
plutil -insert CFBundleExecutable -string Crowd $crowd/Info.plist
plutil -insert CFBundleIdentifier -string test.crowd $crowd/Info.plist
before=$(/tmp/menubar)
open -n /tmp/Crowd.app --args 12; sleep 8; shot crowded bar; crowded=$(/tmp/menubar seen) || { grep 'menu bar:' $log | tail; fail "The menus of an app pushed the weather out: $crowded"; }
sleep 9; after=$(/tmp/menubar); echo "CROWDED $before; $crowded; $after"
grep 'no room.*test.crowd' $log || fail "The menus of the test app did not crowd the menu bar."
[ "$before" = "$after" ] || fail "The hours did not come back."
pgrep -x WeathaDock >/dev/null || fail "The app stopped."
stop

# Every word that can be switched on.
settings "{\"locations\":[$one,$two],\"activeZip\":\"60601\",\"rotate\":[\"60601\",\"80202\"],\"launchAtLogin\":false,\"taskbar\":{\"condition\":true,\"highLow\":true,\"hint\":true,\"hours\":8}}"
start; sleep 15; shot words-turns bar; /tmp/menubar || fail "With the words, the weather is not left of the play button."
stop; settings "{\"locations\":[$one],\"activeZip\":\"60601\",\"launchAtLogin\":false,\"taskbar\":{\"condition\":true,\"highLow\":true,\"hint\":true,\"hours\":8}}"
start; sleep 10; shot words bar; /tmp/menubar || fail "With the words, the weather is not left of the play button."
grep -q 'words=true' $log || fail "The words are missing."
stop

# The hours turned off, with the setting of the first versions.
settings "{\"locations\":[$one],\"activeZip\":\"60601\",\"launchAtLogin\":false,\"menuBarHours\":0}"
start; sleep 10; shot single-off bar
/tmp/menubar || fail "Without the hours, the weather is not left of the play button."
stop; settings "{\"locations\":[$one],\"activeZip\":\"60601\",\"launchAtLogin\":false}"

# An alert, from a kept forecast: without a connection it stays.
python3 - "$dir/forecast-cache.json" <<'PY'
import json, sys
cache = json.load(open(sys.argv[1]))
cache["60601"]["alerts"] = [{"id": "test", "event": "Winter Storm Warning", "severity": "Severe", "amount": "Snow 4–8 in", "replaces": [], "headline": "", "description": "", "instruction": "", "onset": None, "ends": None, "expires": None}]
json.dump(cache, open(sys.argv[1], "w"))
PY
open --env WEATHADOCK_LOG=$log --env HTTPS_PROXY=http://127.0.0.1:9 /Applications/WeathaDock.app; sleep 6; shot alert bar
grep 'words=' $log | tail -1 | grep -q 'words=true' || { grep 'menu bar:' $log | tail -5; fail "The alert is not in words in the menu bar."; }
stop
[ -s "$dir/crash.log" ] && fail "The app reported a crash."
grep -v '^now:' $log | cut -c1-200 | tail -60
exit 0
