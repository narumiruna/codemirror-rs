---
codemirror-rs: patch
$type: fix
---

Use stored line boundaries in composition start and edit planning. Map eligible secondary edits without rejecting content CR or LF positions as raw CRLF interiors.
