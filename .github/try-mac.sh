set +e
ps aux | grep -i -E "notif|usernote" | grep -v grep | cut -c1-200
launchctl print-disabled gui/$(id -u) | grep -i notif
LS=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
mkdir -p /tmp/n; (sleep 3) | target/debug/examples/notify /tmp/n > /dev/null 2>&1 & sleep 4; kill %1
note='{"Show":[1,{"key":"a/b","app":"Timer","icon":null,"title":"Tea","body":"b","buttons":[["more","More"]],"silent":false}]}'
try() { # name, folder, register, how
  local id=dev.example.try-$1 app="$2/Cell.app"; rm -rf "$app"; mkdir -p "$2"; cp -R /tmp/n/Cell.app "$app"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $id" "$app/Contents/Info.plist"; codesign --force --sign - "$app" 2>/dev/null
  [ "$3" = yes ] && $LS -f "$app"
  echo "--- $1: $2, registered $3, started by $4"
  rm -f /tmp/in /tmp/out-$1; mkfifo /tmp/in; touch /tmp/out-$1
  if [ "$4" = open ]; then open -g -n --stdin /tmp/in --stdout /tmp/out-$1 --stderr /tmp/out-$1 "$app" --args notifier & else "$app/Contents/MacOS/Cell" notifier < /tmp/in > /tmp/out-$1 2>&1 & fi
  ( sleep 1; echo "$note"; sleep 6 ) > /tmp/in
  cat /tmp/out-$1
  log show --last 20s --info --debug --predicate "(process == \"usernoted\" OR process == \"Cell\" OR process == \"UserNotificationCenter\" OR process == \"NotificationCenter\") AND eventMessage CONTAINS \"$id\"" --style compact 2>/dev/null | grep -v "connection\]" | cut -c1-330 | tail -14
}
A="$HOME/Library/Application Support/cell"
try a "$A" no direct
try b "$A/b" yes direct
try c "$A/c" yes open
try d "$HOME/Applications" yes open
osascript -e 'tell application "System Events" to get name of every process' | tr ',' '\n' | grep -i notif
