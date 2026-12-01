---
codemirror-rs: patch
$type: fix
---

Accept observed selection endpoints within line content, including between a content CR and LF, without accepting positions inside a raw CRLF ending.
