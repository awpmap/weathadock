#!/bin/bash
# For CircleCI's throwaway Macs only: lets the job take screenshots and work with Finder and the
# keyboard, which macOS otherwise asks a person about. CircleCI documents this way of doing it:
# https://circleci.com/docs/guides/test/testing-macos/
set -eu
[ "${CIRCLECI:-}" = true ] || { echo "This is for CircleCI only."; exit 1; }
csrutil status

# macOS asks on behalf of the program that started the job, so allow each one above this script,
# under its real path (/tmp is a link).
clients=$(pid=$$; while [ "$pid" -gt 1 ]; do ps -o comm= -p "$pid"; pid=$(ps -o ppid= -p "$pid" | tr -d ' '); done | grep '^/' | xargs -n 1 realpath | sort -u)
now=$(date +%s)
sql=""
allow() { # service, client, what it may control
  sql+="replace into access (service,client,client_type,auth_value,auth_reason,auth_version,indirect_object_identifier_type,indirect_object_identifier,flags,last_modified) values ('$1','$2',1,2,4,1,0,'$3',0,$now);"
}
while read -r client; do
  echo "Allowing $client"
  allow kTCCServiceScreenCapture "$client" UNUSED
  allow kTCCServiceAccessibility "$client" UNUSED
  allow kTCCServicePostEvent "$client" UNUSED
  allow kTCCServiceAppleEvents "$client" com.apple.finder
  allow kTCCServiceAppleEvents "$client" com.apple.systemevents
done <<< "$clients"
for db in "/Library/Application Support/com.apple.TCC/TCC.db" "$HOME/Library/Application Support/com.apple.TCC/TCC.db"; do
  sudo sqlite3 "$db" "$sql"
done
sudo killall tccd || true
sleep 2

failed=0
screencapture -x /tmp/allowed.png && sips -g pixelWidth -g pixelHeight /tmp/allowed.png || failed=1
osascript -e 'with timeout of 10 seconds' -e 'tell application "Finder" to get name of startup disk' -e 'end timeout' || failed=1
osascript -e 'with timeout of 10 seconds' -e 'tell application "System Events" to key code 53' -e 'end timeout' || failed=1
# The first screenshot brings up one more question, which would cover the app in all the others.
osascript -e 'with timeout of 10 seconds' -e 'tell application "System Events" to tell process "UserNotificationCenter" to click button "Allow" of window 1' -e 'end timeout' || echo "No question to answer."
if [ $failed = 1 ]; then
  for db in "/Library/Application Support/com.apple.TCC/TCC.db" "$HOME/Library/Application Support/com.apple.TCC/TCC.db"; do
    sudo sqlite3 "$db" "select service,client,client_type,auth_value,indirect_object_identifier from access where client like '%agent'" || true
  done
  exit 1
fi
