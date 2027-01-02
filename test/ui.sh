#!/bin/sh
# Runs a UI test in a real window on a virtual screen, with a real keychain. Linux only.
# Needs: xvfb, openbox, webkit2gtk-driver, gnome-keyring, dbus, xdotool, imagemagick, dunst, libayatana-appindicator3.
# Usage: test/ui.sh test/manager.mjs, and what goes after that name goes to the test.
exec xvfb-run -a -s "-screen 0 1280x860x24" dbus-run-session -- sh -c '
  export XDG_DATA_HOME="$(mktemp -d)" XDG_RUNTIME_DIR="$(mktemp -d)" WEBKIT_DISABLE_COMPOSITING_MODE=1
  printf test | gnome-keyring-daemon --unlock --components=secrets >/dev/null 2>&1
  openbox >/dev/null 2>&1 &
  sleep 0.5
  node "$@"
  code=$?
  rm -rf "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR"
  exit $code' sh "$@"
