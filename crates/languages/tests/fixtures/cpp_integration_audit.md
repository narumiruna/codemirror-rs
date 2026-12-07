# C++ integration audit

The package-level editor and mount probes below cover specific inputs. The whole-header replay now matches the pinned parser on the selected headers. This does not establish parity on arbitrary C++ inputs.

## Passing evidence

- `cpp_fence_host.mjs` loads the pinned archives for `@codemirror/lang-cpp` 6.0.3 and `@lezer/cpp` 1.1.6. It verifies the `cpp` and `cppLanguage` exports, the factory's shared language, and its empty support array.
- `cpp_fork_stages.mjs` captures 240 template, declarator, concept, macro, and damaged-input cases. The native replay compares strict failure offsets and the named nodes, depth, ranges, and packed flags of both the stopped and completed trees. The parser uses the pruned recovery frontier. When `>>` advances a fork farther than its peers and the parser is not recovering, the earlier stopped branches cannot win the stage.
- `cpp_fence_host.rs` checks the physical tree and buffer words of a Markdown fence with three included ranges. It checks every donor object's identity. At EOF two objects survive the prefix publication. A later edit inside the split comment retains 15 objects from the completed mount. The retained state keeps its old tree. `markdown_unit_cpp.rs` also checks that a strict inner failure rejects an edit at document offset 129 instead of silently omitting the mount.
- [The X11 probe](../../../parity-tests/host-probes/x11/cpp/replay.sh) measures a real GPUI scroll view, stages private work, edits the heading, discards a stale ticket, and publishes EOF. It checks the named tree hash, gap and body metadata, bracket match, indentation result and fold against the pin. The covered lengths are 3000, 3002, and 8555 UTF-16 units. Run with `bash` from the prepared X11 probe build directory.

## Header replay

The mandatory [test](../../../parity-tests/tests/cpp_headers.rs) reads two [synthetic reductions](../../../parity-tests/tests/fixtures/cpp_header_reductions.jsonl). It needs neither Ubuntu headers nor npm archives. Run from the repository root:

```sh
cargo test --locked -p codemirror-parity-tests --test cpp_headers
```

To regenerate the reference, use Node with `module.findPackageJSON` and an archive directory in the layout used by [pinnedModules](../../../parity-tests/tests/fixtures/pinned_modules.mjs). The helper verifies the npm SHA-512 pins from `docs/codemirror-upstream.json`. Set `PINNED_ARCHIVES` to the absolute archive directory. If no cache is available, this Bash command prepares the C++, Rust and stylesheet archives from the public pins. It requires `curl`, `tar`, and network access only during preparation:

```sh
set -eu
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PINNED_ARCHIVES="$work/archives"
node --input-type=module - "$work" <<'JS'
import {pinnedModules} from './crates/parity-tests/tests/fixtures/pinned_modules.mjs';
const modules = pinnedModules(process.env.PINNED_ARCHIVES, process.argv[2]);
for (const lang of ['cpp', 'rust', 'css', 'less', 'sass']) modules.install(`@codemirror/lang-${lang}`);
JS
```

Run the captures in the same shell:

```sh
set -eu
capture=crates/languages/tests/fixtures/cpp_headers.mjs
node "$capture" "$PINNED_ARCHIVES" > /tmp/cpp-reductions.jsonl
diff --strip-trailing-cr crates/parity-tests/tests/fixtures/cpp_header_reductions.jsonl /tmp/cpp-reductions.jsonl
```

The optional replay uses nine ASCII headers from Ubuntu `libstdc++-15-dev:amd64` `15.2.0-16ubuntu1` and `libc6-dev:amd64` `2.43-2ubuntu2.7`. The [generator](cpp_headers.mjs) specifies each relative path and checks its SHA-256 before parsing. On an Ubuntu host with those versions installed, run:

```sh
node "$capture" "$PINNED_ARCHIVES" /usr/include > /tmp/cpp-headers.jsonl
CPP_HEADER_ORACLE=/tmp/cpp-headers.jsonl cargo test --locked -p codemirror-parity-tests --test cpp_headers -- --ignored --exact full_truncated_and_edited_ubuntu_headers
```

Alternatively, extract both `.deb` files with `dpkg-deb -x` into one directory and replace `/usr/include` with that directory's `usr/include`. No installation or root access is required. For all nine headers, the byte and UTF-16 parsers now match the strict offsets and recovering node rows (depth, term, range and packed flag) on the full file, its half-file prefix and an insertion at that boundary. The UTF-16 state replay also checks the edited and retained trees. The previous `stdio.h` mismatch and seven work-limit failures no longer reproduce on these inputs.
