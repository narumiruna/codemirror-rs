---
codemirror-rs: patch
$type: fix
---

Keep independent styles with equal One Dark rules at their own paint priority. A fallback shares priority with an active style only when both use the original One Dark definition.
