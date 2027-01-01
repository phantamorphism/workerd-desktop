#!/bin/sh
# Does what its arguments say. What it's given is on stdin and in the folder it starts in.
case "$1" in
  upper) cat; tr a-z A-Z < in/words.txt > out.txt; echo "progress: half way" >&2; echo "a line for the log" >&2; sleep "${2:-0}";;
  wait) sleep "$2"; echo waited;;
  fail) echo "what went before"; exit 3;;
  env) pwd; env | grep -c ^CELL_; echo "$CELL_RUN"; shift; printf '%s\n' "$@";;
  # Leaves something behind that doesn't listen to SIGTERM.
  leave) (trap '' TERM; sleep 987) & sleep "$2";;
  link) ln -s /etc/hostname name;;
esac
