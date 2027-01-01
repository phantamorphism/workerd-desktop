#!/bin/sh
# Lets someone try an update by hand, beside the Cell that they use and without touching it: a clone of this commit
# with an origin of its own that's one version ahead, and a home folder of its own for the data.
# Usage, in a clone of this repo: test/try-update.sh            then Settings > Update
# What comes after it goes to `cell`, such as: test/try-update.sh examples/chat
set -eu
repo=$(git rev-parse --show-toplevel)
at=$(mktemp -d "${TMPDIR:-/tmp}/cell-try.XXXXXX")
at=$(cd "$at" && pwd -P)
g() { git -c user.name=try -c user.email=try@example.com -c init.defaultBranch=main "$@"; }
g init -q --bare "$at/origin.git"
g -C "$repo" push -q "$at/origin.git" HEAD:refs/heads/main
g clone -q "$at/origin.git" "$at/clone"
g clone -q "$at/origin.git" "$at/work"
(cd "$at/work" && VERSION=0.99.0 node scripts/version.mjs >/dev/null 2>&1 && g commit -qam 0.99.0 && g tag v0.99.0 && g push -q origin main v0.99.0)
rm -rf "$at/work"
# What's built already needs no building again. On a Mac's disk this copy takes no room.
[ -d "$repo/target/debug" ] && mkdir "$at/clone/target" && { cp -Rc "$repo/target/debug" "$at/clone/target/" 2>/dev/null || cp -R "$repo/target/debug" "$at/clone/target/"; }
(cd "$at/clone" && npm ci --no-audit --no-fund --loglevel error)
mkdir "$at/home"
echo "Everything is in $at. Quit this Cell when you're done, and then: rm -rf $at"
unset CELL_DATA
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" npm_config_cache="$(npm config get cache)"
export HOME="$at/home" XDG_DATA_HOME="$at/home" CELL_SECRETS=file
cd "$at/clone"
exec node packages/sdk/cli.mjs "$@"
