---
codemirror-rs: patch
$type: fix
---

Preserve stored line boundaries in Markdown code mounts, including segments split by quote prefixes. Keep YAML frontmatter wrapper and body ranges aligned when a content CR comes before a stored LF.
