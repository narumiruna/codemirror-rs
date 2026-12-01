---
codemirror-rs: minor
$type: feat
---

Add undo and redo for lossless UTF-16 editors. Preserve surrogate units and stored breaks in inverse edits, and lazily map both history branches after unrecorded edits.
