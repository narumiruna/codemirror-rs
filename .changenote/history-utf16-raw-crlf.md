---
codemirror-rs: patch
$type: fix
---

Count a recorded raw CRLF ending as one unit in UTF-16 history JSON. Keep unchanged bytes on restore, use LF for restored insertions' logical breaks, and reject endpoints or joins that cannot be expressed in the upstream wire.
