#!/usr/bin/env bash
# Run a cobalt-uia script (one command per line) against the running Cobalt and print each reply.
# Usage: scripts/uia/run.sh scripts/uia/smoke.txt [--pid N]
set -u
cd "$(dirname "$0")/../.."
script="$1"; shift
target/debug/cobalt-uia.exe "$@" batch < "$script" | paste -d '\t' <(grep -v '^\s*#' "$script" | grep -v '^\s*$') - | while IFS=$'\t' read -r cmd reply; do
  printf '%-60.60s %s\n' "$cmd" "${reply:0:400}"
done
