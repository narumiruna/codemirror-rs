---
codemirror-rs: minor
$type: fix
---

Match CodeMirror's default single selection in bare editors and Minimal Setup. To keep multiple selection ranges, install `ALLOW_MULTIPLE_SELECTIONS.of(true)` before you create or restore the state, or use Basic Setup for later selections. Tag auto-close keeps the caller's configured selection policy when planning an edit.
