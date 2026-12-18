#!/usr/bin/env bash
set -euo pipefail

# Exercise the packaged executable without opening a window or launching a game.
home="$(mktemp -d)"
trap 'rm -rf "$home"' EXIT
export HOME="$home" XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config"
status=0
timeout 60 "$@" --launch >"$home/output" 2>&1 || status=$?
if [[ "$status" != 1 ]] || ! grep -Fxq 'usage: arcana --launch <id>' "$home/output"; then
  cat "$home/output" >&2
  exit 1
fi
