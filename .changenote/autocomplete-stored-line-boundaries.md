---
codemirror-rs: patch
$type: fix
---

Keep CR content in completion prefixes on structured `Text`. Accept source query positions at a stored line end after a content CR, while still rejecting positions inside raw CRLF endings.
