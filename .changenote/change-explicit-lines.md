---
codemirror-rs: minor
$type: fix
---

Preserve explicit `Text` line boundaries in change sets, state edits, and undo and redo. The UTF-16 change-set codec preserves LF and CR inside a line. Collaboration receipts reject replacements that change line boundaries without changing bytes.
