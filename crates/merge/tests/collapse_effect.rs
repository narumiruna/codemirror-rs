//! Replay pane-local expansion transactions from @codemirror/merge 6.13.0.

use std::sync::Arc;

use codemirror_merge::{
    CollapseConfig, MergeView, MergeViewConfig, Side, UnifiedMerge, get_chunks,
};
use codemirror_state::{
    Change, ChangePermission, ChangeSet, EditError, EditorState, Extension, Transaction,
    TransactionExtension, change_filter, transaction_extender, transaction_filter,
};
use serde_json::{Value, json};

const SIDES: [Side; 2] = [Side::A, Side::B];

#[test]
fn expansion_effects_follow_the_pinned_pane_and_transaction_coordinates() {
    for row in cases() {
        let name = row["name"].as_str().unwrap();
        let extension = if row["rejectChanges"] == true {
            change_filter(|_, _| ChangePermission::Reject)
        } else {
            Extension::default()
        };
        let mut pair = view(&row, extension);
        let side = if row["side"] == "a" { Side::A } else { Side::B };
        assert_eq!(snapshot(&pair), row["initial"], "{name}: initial");
        let chunks = get_chunks(pair.state(side)).unwrap().unwrap().0;
        let drafts: Vec<_> = row["drafts"]
            .as_array()
            .unwrap()
            .iter()
            .map(draft)
            .collect();
        if drafts.len() == 1 {
            pair.dispatch(side, drafts.into_iter().next().unwrap())
                .unwrap();
        } else {
            pair.dispatch_batch(side, drafts).unwrap();
        }
        assert_eq!(snapshot(&pair), row["final"], "{name}: final");
        let [a, b] = SIDES.map(|side| get_chunks(pair.state(side)).unwrap().unwrap().0);
        assert!(Arc::ptr_eq(&a, &b), "{name}: shared chunks");
        assert_eq!(
            Arc::ptr_eq(&chunks, &a),
            row["keptChunks"] == true,
            "{name}"
        );
    }
}

#[test]
fn expansion_uses_the_effects_accepted_by_filters_and_extenders() {
    let row = cases().next().unwrap();
    let extension = Extension::group([
        transaction_filter(|_, tr| {
            Ok(if tr.is_user_event("fold.discard") {
                Transaction::default()
            } else {
                tr
            })
        }),
        transaction_extender(|_, tr| TransactionExtension {
            effects: tr
                .is_user_event("fold.extend")
                .then(|| UnifiedMerge::expand_effect(0))
                .into_iter()
                .collect(),
            ..TransactionExtension::default()
        }),
    ]);
    let mut pair = view(&row, extension);
    pair.dispatch(
        Side::A,
        Transaction::default()
            .with_effects([UnifiedMerge::expand_effect(0)])
            .with_user_event("fold.discard"),
    )
    .unwrap();
    assert_eq!(snapshot(&pair), row["initial"]);
    pair.dispatch(
        Side::A,
        Transaction::default().with_user_event("fold.extend"),
    )
    .unwrap();
    assert_eq!(snapshot(&pair), row["final"]);
}

#[test]
fn invalid_later_edit_does_not_publish_earlier_expansion() {
    let row = cases().next().unwrap();
    let mut pair = view(&row, Extension::default());
    let chunks = get_chunks(pair.state(Side::A)).unwrap().unwrap().0;
    let result = pair.dispatch_batch(
        Side::A,
        [
            draft(&row["drafts"][0]),
            Transaction::new(ChangeSet::single(Change::new(0..1024, "x")).unwrap()),
        ],
    );
    assert_eq!(result, Err(EditError::InvalidRange));
    assert_eq!(snapshot(&pair), row["initial"]);
    for side in SIDES {
        assert!(Arc::ptr_eq(
            &chunks,
            &get_chunks(pair.state(side)).unwrap().unwrap().0
        ));
    }
}

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_collapse_effect.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn view(row: &Value, extension: Extension) -> MergeView {
    let [a, b] = [0, 1].map(|i| {
        EditorState::with_extensions(
            row["initial"][i]["doc"].as_str().unwrap(),
            extension.clone(),
        )
        .unwrap()
    });
    MergeView::new(
        a,
        b,
        MergeViewConfig {
            collapse_unchanged: Some(CollapseConfig {
                margin: number(&row["collapse"]["margin"]),
                min_size: number(&row["collapse"]["minSize"]),
            }),
            ..MergeViewConfig::default()
        },
    )
    .unwrap()
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn draft(draft: &Value) -> Transaction {
    let changes = draft["edit"]
        .as_array()
        .map_or_else(ChangeSet::default, |edit| {
            let pos = number(&edit[0]);
            ChangeSet::single(Change::new(pos..pos, edit[1].as_str().unwrap())).unwrap()
        });
    let effects = draft["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|position| UnifiedMerge::expand_effect(number(position)));
    Transaction::new(changes).with_effects(effects)
}

fn snapshot(pair: &MergeView) -> Value {
    json!(SIDES.map(|side| {
        let hidden: Vec<_> = pair
            .projection()
            .collapsed_ranges(side)
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        json!({"doc": pair.state(side).text().as_str(), "hidden": hidden})
    }))
}
