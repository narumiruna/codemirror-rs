use std::sync::{Arc, Mutex};

use codemirror_collab::Collab;
use codemirror_state::{
    Change, ChangeSet, EditError, EditorState, Extension, StateEffectType, Text, Transaction,
    TransactionExtension, transaction_extender, transaction_filter,
};

#[test]
fn standalone_filter_replacements_are_prepared_before_later_hooks() {
    let source = "é🦊x";
    let mut actual = Vec::new();
    for name in ["edit", "effect only"] {
        let mark = StateEffectType::new();
        let observed = Arc::new(Mutex::new(Vec::new()));
        let observe = |hook: &'static str| {
            let observed = observed.clone();
            move |tr: &Transaction| {
                let label = format!("{}:{}", scope_label(tr, source), time_label(tr));
                observed.lock().unwrap().push(format!("{hook}:{label}"));
                label
            }
        };
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                transaction_filter({
                    let observe = observe("filter");
                    move |_, tr| {
                        if tr.is_user_event("replacement") {
                            observe(&tr);
                        }
                        Ok(tr)
                    }
                }),
                transaction_filter(move |_, tr| {
                    if !tr.is_user_event("draft") {
                        return Ok(tr);
                    }
                    let changes = if name == "edit" {
                        ChangeSet::single(Change::new(0..2, "λ"))?
                    } else {
                        ChangeSet::default()
                    };
                    let replacement = Transaction::new(changes).with_user_event("replacement");
                    Ok(if name == "edit" {
                        replacement
                    } else {
                        replacement.with_time(0)
                    })
                }),
                transaction_extender({
                    let observe = observe("extend");
                    let mark = mark.clone();
                    move |_, tr| TransactionExtension {
                        effects: tr
                            .is_user_event("replacement")
                            .then(|| mark.of(observe(tr)))
                            .into_iter()
                            .collect(),
                        ..Default::default()
                    }
                }),
            ]),
        )
        .unwrap();
        let mut collab = Collab::new("a", 7, &state).with_shared_effects({
            let mark = mark.clone();
            move |tr| {
                tr.effects()
                    .iter()
                    .filter(|e| e.get(&mark).is_some())
                    .cloned()
                    .collect()
            }
        });
        let draft = Transaction::new(ChangeSet::single(Change::new(6..7, "?")).unwrap())
            .with_user_event("draft");
        collab.apply_local(&mut state, draft).unwrap();
        let queue = collab.sendable_updates().to_vec();
        let [update] = queue.as_slice() else {
            panic!("{name}: expected one update");
        };
        let [effect] = update.effects() else {
            panic!("{name}: expected one effect");
        };
        let origin = update.origin().unwrap();
        let wire = update
            .changes()
            .to_utf16_json(collab.synced_text())
            .unwrap();
        collab.receive_updates(&mut state, 7, &queue).unwrap();
        actual.push(format!(
            "{name}\t{}\t{}\t{}\t{wire}\t{}\t{}\t{}\t{}",
            observed.lock().unwrap().join(","),
            effect.get(&mark).unwrap(),
            state.text().as_str(),
            scope_label(origin, source),
            time_label(origin),
            collab.synced_version(),
            collab.sendable_updates().len(),
        ));
    }
    let expected = include_str!("fixtures/collab_standalone_replacement_hooks.tsv").trim_end();
    assert_eq!(actual.join("\n"), expected);
}

fn scope_label(tr: &Transaction, source: &str) -> &'static str {
    let mut wrong = Text::new(format!("{source}!"));
    match tr.changes().apply_to(&mut wrong) {
        Err(EditError::MismatchedLength) => "bound",
        Ok(()) => "unbound",
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

fn time_label(tr: &Transaction) -> &'static str {
    match tr.time() {
        Some(0) => "zero",
        Some(1_000_000_000_000..) => "epoch",
        None => "missing",
        Some(time) => panic!("unexpected timestamp: {time}"),
    }
}
