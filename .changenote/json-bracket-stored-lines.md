---
codemirror-rs: patch
$type: fix
---

Use stored line boundaries for JSON bracket matching and parent selection. Count a content CRLF pair as two UTF-16 units in a bracket scan, while still counting a raw CRLF ending as one.
