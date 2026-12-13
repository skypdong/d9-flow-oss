#!/usr/bin/env bash
set -euo pipefail

api_pid=''
web_pid=''

# Stops and reaps the child services owned by this entrypoint.
# Runs on service failure, normal exit, and container termination.
cleanup() {
    trap - EXIT INT TERM
    if [[ -n "$api_pid" ]]; then kill -TERM "$api_pid" 2>/dev/null || true; fi
    if [[ -n "$web_pid" ]]; then kill -TERM "$web_pid" 2>/dev/null || true; fi
    if [[ -n "$api_pid" ]]; then wait "$api_pid" 2>/dev/null || true; fi
    if [[ -n "$web_pid" ]]; then wait "$web_pid" 2>/dev/null || true; fi
}

trap cleanup EXIT
trap 'exit 0' INT TERM

/app/d9-flow-server &
api_pid=$!
nginx -g 'daemon off;' &
web_pid=$!

# If either service fails, stop its sibling and let Compose restart the app.
set +e
wait -n "$api_pid" "$web_pid"
status=$?
if [[ "$status" -eq 0 ]]; then status=1; fi
exit "$status"
