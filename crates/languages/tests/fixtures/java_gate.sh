#!/usr/bin/env bash
# Run at repository root. Supply SRI-pinned npm archives as the first argument.
set -euo pipefail
archives=${1:?offline archive root required}
fixtures=crates/languages/tests/fixtures
out=$(mktemp)
trap 'rm -f "$out"' EXIT
for probe in java_byte_fragments java_deferred_services java_fence_host java_frontmatter java_generic_cutoffs java_recovery_matrix java_timed_private markdown_unit_java; do
    node "$fixtures/$probe.mjs" "$archives" > "$out"
    diff --strip-trailing-cr -q "$fixtures/$probe.jsonl" "$out"
done
node "$fixtures/wast_xml_timed_host.mjs" "$archives" --java > "$out"
diff --strip-trailing-cr -q "$fixtures/java_timed_host.jsonl" "$out"
for crate in languages parity-tests; do
    targets=()
    for file in crates/$crate/tests/*java*.rs; do
        [[ $file == *javascript* ]] && continue
        targets+=(--test "$(basename "${file%.rs}")")
    done
    cargo test --locked --offline -p "codemirror-$crate" "${targets[@]}"
done
cargo test --locked --offline -p codemirror-languages --lib language::java::
node crates/parity-tests/tests/fixtures/java_pinned_grammar.mjs "$archives" --audit > "$out"
JAVA_AUDIT_FIXTURE="$out" cargo test --locked --offline -p codemirror-languages --lib measure_pinned_java_residuals -- --ignored
