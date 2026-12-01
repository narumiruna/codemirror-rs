---
codemirror-rs: patch
$type: fix
---

Use stored line bounds for configured C++, Go, Java, Rust, WAST, and Lezer grammar bracket queries. Keep valid marked endpoints after content CR and continue to reject matches that split a raw CRLF ending.
