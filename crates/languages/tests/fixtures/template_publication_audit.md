# Stock template publication (UTF-16)

`template_mounted_publication.mjs` uses the archived packages and the public CodeMirror state, syntax, completion and force-parsing APIs. `template_mounted_publication.rs` installs `angular_extension`, `vue_extension`, `jinja_utf16_extension`, `liquid_utf16_extension` and `php_utf16_extension`. It delivers tickets to the worker that each factory installs. It does not attach a second parser to the view.

- After the 3100-dot comment, the initial cutoff is 3000. At 3135, all five factories return HTML data. The explicit HTML completion source returns no result there. After adoption, the same position returns JavaScript data, the fixed completion catalog and the local name `n`. The number highlight becomes visible. The old state does not change.
- A token can cross a cutoff. In the long script case, the HTML root ends at 3408 and the JavaScript tree ends at 3001. The body anchor still supplies JavaScript data at 3200. Coverage comes from the job target, not a root length. A second probe checks numeric selector routing across an Angular or Vue region inside the initial prefix.
- An initial tail edit retains the 3000-unit cutoff in the pinned case. An idle ticket from before the edit cannot publish. A filtered publication can retry on an input update without another parser round. Replaying its effect on a sibling edit of the same length cannot install the old tree.
- Initial work and edit work use one quota of 12,000 live position rounds across all selected grammars. The initial target is at most 3000 units. Edits map the previous coverage and viewport. A host wake supplies its own round limit. A completed HTML token does not exempt its JavaScript body from either limit. The independent parser for a separate document does not install the view worker.

**Limits.** A round can scan a whole token. Input copies, mount selection, closing a staged tree, layout and service construction are not constant-time operations. An exhausted synchronous quota can leave the new revision without a published snapshot until an idle wake. A new cutoff or edit starts new host work. The installed worker can skip selected unchanged script bodies; the standalone mixed job starts cold. A host must deliver the view worker's tickets. This replay does not test browser idle time or an OS event loop.

**Configured parsers.** `template_viewport_extension_utf16(bundle)` gives a configured bounded template the stock viewport policy. For all five packages the strict JSON body at 3130 is outside the initial 3000-unit cutoff. The edit succeeds. Entering the invalid body during idle work reports the absolute error at 3130; the field keeps its prefix. With valid input, the field adopts the JSON tree and routes JSON data. Without the wrapper the configured attachment still rejects the edit synchronously. Opaque synchronous callbacks keep their direct behavior even inside the wrapper. The byte facade is not the UTF-16 view attachment tested here.

**Mounted identity.** `template_leaf_identity.mjs` compares real `MountedTree.tree` object identity before and after 30 edits across the five factories. Rust compares pointers to the installed script trees. Above the pinned 4096-unit threshold, all five reuse a complete top-level script with unchanged guards on both sides. Angular and Vue can also keep a first script before an unrelated tail edit or a last script shifted by an earlier edit. The contiguous template overlay has open edges; Jinja, Liquid and PHP replace those two edge scripts. Body edits, edits at the element edge and the short input do not share the script in these probes. Rust skips the selected child parser and shares its existing immutable tree; it rebuilds mount coordinates and service caches for the new revision.

The reuse check requires a complete prior publication and stock script routes. The new HTML selection must match the prior element and script body in one unchanged gap. At an edited edge, the gap must include a complete unchanged sibling and the lookahead margin. Nested elements and template overlays require sibling guards on both sides. The guarded span must fit in one included HTML range in each revision; it cannot cross an excluded template token.

`crates/parity-tests/host-probes/x11/template/browser.mjs` observes the five stock factories in a browser `EditorView`. After an edit inside the first of two nested scripts, the browser replaces the first script tree and retains the second. `template_leaf_identity.rs` checks those two identities after the Rust worker publishes. The browser also observes shared objects *inside* the changed script. The Rust test does not assert that finer-grained sharing or reproduce browser timer scheduling.

From the repository root:

```sh
set -o pipefail
f=crates/languages/tests/fixtures/template_mounted_publication
node "$f.mjs" target/cm-reference/archives | cmp - "$f.jsonl"
f=crates/languages/tests/fixtures/template_leaf_identity
node "$f.mjs" target/cm-reference/archives | cmp - "$f.jsonl"
cargo test --locked -p codemirror-languages --test template_mounted_publication --test template_leaf_identity
```
