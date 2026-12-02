---
codemirror-rs: patch
$type: fix
---

Use stored line bounds for XML and YAML bracket queries. Treat content CR as a valid custom delimiter without matching half of a raw CRLF ending.
