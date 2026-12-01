---
codemirror-rs: patch
$type: fix
---

Use stored line breaks for Markdown block parsing and incremental boundaries. Embedded CR and LF no longer create extra fences or HTML blocks in the tested cases. Inline syntax and mounted content keep the original bytes.
