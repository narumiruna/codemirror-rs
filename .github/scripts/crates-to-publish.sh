#!/usr/bin/env bash
set -euo pipefail

packages=$(cargo metadata --locked --no-deps --format-version 1 |
  jq -r '.packages[] | select(.publish == null or (.publish | index("crates-io"))) | [.name, .version] | @tsv')

index=$(mktemp)
trap 'rm -f "$index"' EXIT
pending=()
missing=()
while IFS=$'\t' read -r name version; do
  status=$(curl --silent --show-error --retry 3 --max-time 30 \
    --output "$index" --write-out '%{http_code}' \
    "https://index.crates.io/${name:0:2}/${name:2:2}/$name")
  case "$status" in
    200)
      exists=$(jq -s --arg version "$version" 'any(.[]; .vers == $version)' "$index")
      if [[ $exists == false ]]; then
        pending+=("$name")
      fi
      ;;
    404) missing+=("$name") ;;
    *) printf 'Cannot check %s on crates.io (HTTP %s).\n' "$name" "$status" >&2; exit 1 ;;
  esac
done <<< "$packages"

if [[ -n ${missing[*]:-} ]]; then
  printf 'Trusted Publishing requires an initial publication with an API token for:\n' >&2
  printf '  %s\n' "${missing[@]}" >&2
  exit 1
fi

printf '%s\n' "${pending[*]:-}"
