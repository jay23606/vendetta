#!/bin/sh
# webkit-server.sh PORT VERSION: Playwright's WebKit as a browser server on the host
# network at PORT, in Playwright's image for VERSION (Podman, else Docker), for
# playwright.config.ts's webkit project, on at most E2E_WEBKIT_CPUS CPUs (else
# tests/slot's limit, else 4, or all of a smaller host's: Docker refuses more). Stopping it
# (TERM) removes the container.
set -u
port=$1 version=$2
rt=${E2E_RUNTIME:-$(command -v podman || command -v docker)}
name=vendetta-e2e-webkit-$port
web=$(cd "$(dirname "$0")/.." && pwd)
cpus=$(getconf _NPROCESSORS_ONLN)
[ "$cpus" -lt 4 ] || cpus=4
"$rt" rm -f -t 0 "$name" >/dev/null 2>&1
trap '"$rt" rm -f -t 0 "$name" >/dev/null 2>&1; exit 0' TERM INT HUP
"$rt" run --rm --init --name "$name" --network host --user pwuser \
  --cpus="${E2E_WEBKIT_CPUS:-${VENDETTA_TEST_CONTAINER_CPUS:-$cpus}}" \
  -v "$web/node_modules/playwright-core:/pw:ro" "mcr.microsoft.com/playwright:v$version-noble" \
  node /pw/cli.js run-server --port "$port" --host 127.0.0.1 &
wait $!
