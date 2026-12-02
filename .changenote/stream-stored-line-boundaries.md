---
codemirror-rs: patch
$type: fix
---

Use stored `Text` line boundaries for stream language tokenization, indentation, and incremental checkpoints. Preserve CR and LF bytes inside lines without changing the policy for raw input.
