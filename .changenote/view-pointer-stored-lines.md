---
codemirror-rs: patch
$type: fix
---

Use stored line boundaries for pointer clicks and atomic range jumps. Accept a caret between a content CR and a stored LF, and keep rejecting hits inside raw CRLF endings.
