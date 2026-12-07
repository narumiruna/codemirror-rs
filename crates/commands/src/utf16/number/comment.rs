use super::{CommentTokens, EditorState, TransactionPlan};
use crate::{bindings::CommandId, utf16::comment::find_block_with};
use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, Text},
};

/// Token queries and comment searches keep their signed positions. Validate
/// only edits actually emitted: a negative range need not be edited when
/// uncommenting a different range.
pub(super) fn block(s: &EditorState, id: CommandId) -> Result<Option<TransactionPlan>, EditError> {
    let snap = s.snapshot();
    let mut entries = Vec::new();
    for r in snap.selection().ranges() {
        let r = r.ok_or(EditError::InvalidSelection)?;
        let tokens = s
            .context()
            .language_data_objects(r.from, 1.)?
            .iter()
            .find_map(|o| o.get_shared::<CommentTokens>("commentTokens"));
        entries.push((r, tokens));
    }
    if entries
        .iter()
        .any(|(_, t)| t.as_ref().is_none_or(|t| t.block.is_none()))
    {
        return Ok(None);
    }
    let mut ranges = Vec::new();
    for (r, tokens) in &entries {
        let (open, close) = tokens.as_ref().unwrap().block.as_ref().unwrap();
        let signed = |n: f64| {
            if n.fract() == 0. && n.abs() <= (1u64 << 53) as f64 {
                Ok(n as i128)
            } else {
                Err(EditError::InvalidRange)
            }
        };
        let (a, b) = (signed(r.from)?, signed(r.to)?);
        let found = find_block_with(a, b, open, close, |x, y| {
            Ok(snap.slice_doc(x as f64, Some(y as f64)))
        })?;
        ranges.push((a, b, open, close, found));
    }
    let insert = id != CommandId::BlockUncomment && ranges.iter().any(|r| r.4.is_none());
    let mut changes = Vec::new();
    let at = |p| usize::try_from(p).map_err(|_| EditError::InvalidRange);
    for (a, b, open, close, found) in ranges {
        if insert && found.is_none() {
            let left = at(a)?;
            let right = at(b)?;
            let mut prefix = open.clone();
            prefix.push(32);
            let mut suffix = vec![32];
            suffix.extend(close);
            changes.push(Change::new(left..left, s.to_text(&prefix)?.to_checked()?));
            changes.push(Change::new(right..right, s.to_text(&suffix)?.to_checked()?));
        } else if !insert
            && id != CommandId::BlockComment
            && let Some(removals) = found
        {
            for r in removals {
                changes.push(Change::new(at(r.start)?..at(r.end)?, Text::default()));
            }
        }
    }
    if changes.is_empty() {
        return Ok(None);
    }
    Ok(Some(TransactionPlan::new(
        (&ChangeSet::of(snap.text().to_checked()?.len(), changes)?).into(),
    )))
}
