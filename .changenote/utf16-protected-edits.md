---
codemirror-rs: minor
$type: feat
---

Protect ranges or reject all document edits in a UTF-16 transaction plan. Preserve exact accepted and denied geometry, distinguish touching boundaries, and map the explicit selection back over denied edits. Check terminal zero-width wire sections instead of advancing past an exhausted map. Retain zero-width unchanged sections as separators between change groups.
