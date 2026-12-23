#!/usr/bin/env bash
# Start the SSH server the tunnel tests go through (Docker `cobalt-sshd`, localhost:2262, user
# `cobalt`, password `tunnel-pw`), with fresh test keys in target/sshd. It can reach the two test
# databases, as host.docker.internal:1433 and :5433, and nothing else.
#   bash scripts/test-sshd.sh          start (or restart) it
#   bash scripts/test-sshd.sh stop     remove it
# Then: COBALT_TEST_SSH=1 cargo test -p cobalt-driver --test ssh
set -euo pipefail
cd "$(dirname "$0")/.."
docker rm -f cobalt-sshd >/dev/null 2>&1 || true
[ "${1:-}" = stop ] && exit 0
keys=target/sshd
mkdir -p "$keys"
rm -f "$keys"/id_* "$keys"/authorized_keys
ssh-keygen -q -t ed25519 -N '' -C test -f "$keys/id_ed25519"
ssh-keygen -q -t ed25519 -N 'open sesame' -C test -f "$keys/id_locked"
ssh-keygen -q -t rsa -b 2048 -N '' -C test -f "$keys/id_rsa"
ssh-keygen -q -t ed25519 -N '' -C test -f "$keys/id_stranger"
cat "$keys/id_ed25519.pub" "$keys/id_locked.pub" "$keys/id_rsa.pub" > "$keys/authorized_keys"
docker build -q -t cobalt-sshd tests/sshd >/dev/null
root=$(pwd -W 2>/dev/null || pwd)
MSYS_NO_PATHCONV=1 docker run -d --name cobalt-sshd -p 127.0.0.1:2262:22 --add-host host.docker.internal:host-gateway \
  -v "$root/$keys/authorized_keys:/keys/authorized_keys:ro" cobalt-sshd >/dev/null
for _ in $(seq 50); do
  docker logs cobalt-sshd 2>&1 | grep -q 'Server listening' && { echo "cobalt-sshd is up on localhost:2262"; exit 0; }
  sleep 0.2
done
docker logs cobalt-sshd
exit 1
