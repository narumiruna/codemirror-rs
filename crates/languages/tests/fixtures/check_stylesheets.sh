#!/usr/bin/env bash
# From the repository root: bash crates/languages/tests/fixtures/check_stylesheets.sh target/cm-reference/archives
set -eu -o pipefail
archives=${1:?provide the SRI-pinned npm archive directory}
fixtures=crates/languages/tests/fixtures
out=$(mktemp)
trap 'rm -f "$out"' EXIT
for fixture in "$fixtures"/{css,less,sass,stylesheet,html_css}_*.mjs; do
    expected=${fixture%.mjs}.jsonl
    # stylesheet_cutoff.mjs is an imported helper with no oracle output.
    [[ -f $expected ]] || continue
    args=()
    case ${fixture##*/} in
        css_nested_rules_utf16.mjs|css_terminal_operand.mjs|less_terminal_operand.mjs) args+=(--emit);;
    esac
    node "$fixture" "$archives" "${args[@]}" >"$out"
    diff --strip-trailing-cr -q "$expected" "$out"
    printf 'Verified %s\n' "${expected##*/}"
done
for package in languages parity-tests; do
    args=()
    case $package in
        languages) targets=(crates/languages/tests/{css,less,sass,stylesheet,html_css}*.rs);;
        parity-tests) targets=(crates/parity-tests/tests/{css,less,sass,scss}_*.rs crates/parity-tests/tests/*stylesheet*.rs);;
    esac
    for target in "${targets[@]}"; do
        name=${target##*/}
        args+=(--test "${name%.rs}")
    done
    cargo test --locked -p "codemirror-$package" "${args[@]}"
done
cargo test --locked -p codemirror-syntax --lib
