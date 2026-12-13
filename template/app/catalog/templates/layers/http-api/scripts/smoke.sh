#!/usr/bin/env bash
# Post-deploy smoke test: exercises the deployed API end to end.
set -euo pipefail
outputs="${1:-dist/outputs.json}"
url="$(jq -r '.url.value' "$outputs")"
id="smoke-$(date +%s)-$RANDOM"

call() { curl --silent --show-error --fail-with-body --retry 5 --retry-delay 3 --retry-all-errors "$@"; }

echo "smoke: GET $url/health" >&2
call "$url/health" | jq -e '.status == "ok"' >/dev/null

echo "smoke: PUT/GET/DELETE $url/items/$id" >&2
call -X PUT -H 'content-type: application/json' --data '{"name":"smoke test"}' "$url/items/$id" | jq -e '.name == "smoke test"' >/dev/null
call "$url/items/$id" | jq -e --arg id "$id" '.id == $id' >/dev/null
call -X DELETE -o /dev/null "$url/items/$id"
echo "smoke: ok" >&2
