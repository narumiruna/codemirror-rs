---
codemirror-rs: patch
$type: fix
---

Find empty matches inside surrogate pairs in lossless UTF-16 search with bounded negative lookaround, even when the pattern has no `\B`.
