---
codemirror-rs: patch
$type: fix
---

Restore lazy deferred history maps from the CodeMirror UTF-16 field. Keep unavailable deleted spans as logical widths, validate reachable edits, and refuse byte serialization when a native offset is unknown.
