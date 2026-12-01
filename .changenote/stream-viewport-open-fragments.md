---
codemirror-rs: minor
$type: feat
---

Reuse StreamLanguage checkpoints before an open prefix end when widening coverage or editing the unread tail. Replay the final chunk with the pinned 25-unit margin and rebuild if original bytes or line boundaries no longer match.
