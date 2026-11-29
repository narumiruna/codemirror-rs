#!/usr/bin/env bash
set -euo pipefail

: "${CARGO_REGISTRY_TOKEN:?Set the CARGO_REGISTRY_TOKEN repository secret}"

packages=$(cargo metadata --locked --no-deps --format-version 1 |
  jq -r '.packages[] | select(.publish == null or (.publish | index("crates-io"))) | [.name, .version] | @tsv')

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

while true; do
  pending=()
  while IFS=$'\t' read -r name version; do
    status=$(curl --silent --show-error --retry 3 --max-time 30 \
      --output "$work/index" --write-out '%{http_code}' \
      "https://index.crates.io/${name:0:2}/${name:2:2}/$name")
    case "$status" in
      200)
        if jq -es --arg version "$version" 'any(.[]; .vers == $version)' "$work/index" >/dev/null; then
          continue
        else
          test "$?" -eq 1
        fi
        ;;
      404) ;;
      *) printf 'Cannot check %s on crates.io (HTTP %s).\n' "$name" "$status" >&2; exit 1 ;;
    esac
    pending+=(--package "$name")
  done <<< "$packages"

  if (( ${#pending[@]} == 0 )); then
    printf 'All workspace versions are already on crates.io.\n'
    exit 0
  fi
  if cargo publish --locked --registry crates-io "${pending[@]}" 2>&1 | tee "$work/publish.log"; then
    exit 0
  fi
  if ! grep -Eq 'status 429|429 Too Many Requests' "$work/publish.log"; then
    exit 1
  fi

  printf 'crates.io rate limit reached. Retry unpublished packages in 10 minutes.\n'
  sleep 600
done
