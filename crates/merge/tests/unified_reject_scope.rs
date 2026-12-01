//! Replay unified reject candidates from SHA-512-verified @codemirror/merge 6.13.0.

use std::sync::{Arc, Mutex};

use codemirror_merge::{
    UnifiedMergeConfig, get_chunks, get_original_doc, reject_chunk, unified_merge_view,
};
use codemirror_state::{
    Assoc, ChangePermission, EditorState, Extension, MapMode, Text, change_filter,
};
use serde_json::{Value, json};

#[test]
fn unified_reject_scopes_the_candidate_before_change_filtering() {
    for line in include_str!("fixtures/merge_unified_reject_scope.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let a = row["a"].as_str().unwrap();
        let b = row["b"].as_str().unwrap();
        let block = row["block"].as_bool().unwrap();
        let at = usize::try_from(row["at"].as_u64().unwrap()).unwrap();
        let proposals = Arc::new(Mutex::new(Vec::new()));
        let filter = change_filter({
            let proposals = Arc::clone(&proposals);
            move |state, tr| {
                if !tr.is_user_event("revert") {
                    return ChangePermission::Allow;
                }
                let changes = tr.changes();
                let end = state.text().len();
                let map = |pos| changes.map_pos_mode(pos, Assoc::After, MapMode::Simple);
                let edits: Vec<_> = changes
                    .changes()
                    .map(|(range, insert)| json!([range.start, range.end, insert]))
                    .collect();
                proposals.lock().unwrap().push(json!({
                    "edits": edits,
                    "mappedEnd": map(end),
                    "mappedPastEnd": map(end + 1),
                }));
                if block {
                    ChangePermission::Reject
                } else {
                    ChangePermission::Allow
                }
            }
        });
        let mut state = EditorState::with_extensions(
            b,
            Extension::group([
                unified_merge_view(UnifiedMergeConfig::new(Text::new(a))),
                filter,
            ]),
        )
        .unwrap();
        let tx = reject_chunk(&state, Some(at)).unwrap();
        assert_eq!(tx.is_some(), row["handled"], "{name}: handled");
        state.update(tx.unwrap()).unwrap();
        assert_eq!(
            json!(*proposals.lock().unwrap()),
            row["proposals"],
            "{name}: proposal"
        );
        assert_eq!(state.text().as_str(), row["editor"], "{name}: editor");
        assert_eq!(
            get_original_doc(&state).unwrap().unwrap().as_str(),
            row["original"],
            "{name}: original"
        );
        assert_eq!(
            json!(get_chunks(&state).unwrap().unwrap().0.len()),
            row["remaining"],
            "{name}: remaining chunks"
        );
    }
}
