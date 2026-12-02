---
codemirror-rs: patch
$type: fix
---

Export runtime deferred history mappings in the CodeMirror UTF-16 field. Preserve exact line and scalar widths in both branches without re-running transaction hooks. Keep byte history and UTF-16 import behavior unchanged.
