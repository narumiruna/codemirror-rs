//! Provider construction and fixed inputs compared with @codemirror/state 6.7.6.

use std::panic::{AssertUnwindSafe, catch_unwind};

use codemirror_state::{
    Change, ChangeSet, Compartment, EditorState, Extension, Facet, Precedence, StateField,
    Transaction, utf16 as units,
};
use serde_json::{Value, json};

fn fixture() -> (Value, impl Iterator<Item = Value>) {
    let mut rows = include_str!("fixtures/static_only_facets.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    (rows.next().unwrap(), rows)
}

fn rejection<T>(make: impl FnOnce() -> T) -> Option<String> {
    catch_unwind(AssertUnwindSafe(make)).err().map(|error| {
        if let Some(message) = error.downcast_ref::<&str>() {
            (*message).into()
        } else {
            error.downcast_ref::<String>().unwrap().clone()
        }
    })
}

fn combine(inputs: &[&usize]) -> usize {
    inputs.iter().fold(0, |value, input| 10 * value + **input)
}

#[test]
fn byte_static_only_facets_match_the_pin() {
    let (pin, rows) = fixture();
    let observer = Facet::collect();
    let fixed = Facet::define(combine, |options| {
        options.static_only();
        options.enables(|reader| {
            observer.compute_with_dependencies(|deps| deps.facet(&reader), {
                let read = reader.clone();
                move |state| Ok(*state.facet(&read)?)
            })
        });
    });
    let list = Facet::collect_with(|options| options.static_only());
    let dynamic = Facet::collect();
    let field = StateField::new(|_| Ok(7), |value, _| Ok(*value));
    fn rejects<O: Send + Sync + 'static>(
        facet: &Facet<usize, O>,
        field: &StateField<usize>,
    ) -> Value {
        let single = rejection(|| facet.compute(|_| panic!("compute ran")));
        let many = rejection(|| facet.compute_many(|_| panic!("compute_many ran")));
        assert_eq!(
            single,
            rejection(|| facet.compute_with_dependencies(
                |_| panic!("dependency declaration ran"),
                |_| panic!("compute ran")
            ))
        );
        assert_eq!(
            many,
            rejection(|| facet.compute_many_with_dependencies(
                |_| panic!("dependency declaration ran"),
                |_| panic!("compute_many ran")
            ))
        );
        json!({"compute": single, "computeN": many,
            "from": rejection(|| facet.from_field(field.reader(), |_| panic!("from_field ran")))})
    }
    assert_eq!(
        json!([rejects(&fixed, &field), rejects(&list, &field)]),
        pin["rejections"]
    );

    let slot = Compartment::new();
    let content = |low, high| {
        Extension::group([
            fixed.of(low),
            list.of(low),
            Extension::group([fixed.of(high), list.of(high)]).with_precedence(Precedence::High),
        ])
    };
    let mut state = EditorState::with_extensions(
        "x",
        Extension::group([
            field.extension(),
            slot.of(content(1, 2)),
            dynamic.compute(|state| Ok(state.text().len())),
            dynamic
                .compute_many(|state| Ok(vec![10 + state.text().len(), 20 + state.text().len()])),
            dynamic.from_field(field.reader(), |value| *value),
        ]),
    )
    .unwrap();
    for row in rows {
        let step = row["step"].as_str().unwrap();
        let transaction = match step {
            "initial" => None,
            "edit" => Some(Transaction::new(
                ChangeSet::single(Change::new(1..1, "y")).unwrap(),
            )),
            "replace" => {
                Some(Transaction::default().with_effects([slot.reconfigure(content(3, 4))]))
            }
            "remove" => {
                Some(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
            }
            _ => unreachable!(),
        };
        if let Some(transaction) = transaction {
            state.update(transaction).unwrap();
        }
        let context = state.context();
        assert_eq!(
            json!({"step": step, "fixed": *context.facet(&fixed).unwrap(),
            "list": &*context.facet(&list).unwrap(), "observer": &*context.facet(&observer).unwrap(),
            "dynamic": &*context.facet(&dynamic).unwrap()}),
            row
        );
    }
}

#[test]
fn utf16_static_only_facets_match_the_pin() {
    use units::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Facet, FacetDependencies,
        StateField, TextInput, TransactionChanges, TransactionSpec,
    };

    let (pin, rows) = fixture();
    let observer = Facet::collect();
    let fixed = Facet::define(combine, |options| {
        options.static_only();
        options.enables(|reader| {
            observer.compute(|deps| deps.facet(&reader), {
                let read = reader.clone();
                move |state| Ok(*state.facet(&read)?)
            })
        });
    });
    let list = Facet::collect_with(|options| options.static_only());
    let dynamic = Facet::collect();
    let field = StateField::new(|_| Ok(7), |value, _| Ok(*value));
    fn rejects<O: Send + Sync + 'static>(
        facet: &Facet<usize, O>,
        field: &StateField<usize>,
    ) -> Value {
        let declare = |_: &mut FacetDependencies| panic!("dependency declaration ran");
        json!({"compute": rejection(|| facet.compute(declare, |_| panic!("compute ran"))),
            "computeN": rejection(|| facet.compute_many(declare, |_| panic!("compute_many ran"))),
            "from": rejection(|| facet.from_field(field.reader(), |_| panic!("from_field ran")))})
    }
    assert_eq!(
        json!([rejects(&fixed, &field), rejects(&list, &field)]),
        pin["rejections"]
    );

    let slot = Compartment::new();
    let content = |low, high| {
        Extension::group([
            fixed.of(low),
            list.of(low),
            Extension::group([fixed.of(high), list.of(high)]).with_precedence(Precedence::High),
        ])
    };
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(&[b'x' as u16]),
        EditorSelection::single(0, 0),
        Extension::group([
            (&field).into(),
            slot.of(content(1, 2)),
            dynamic.compute(FacetDependencies::document, |state| Ok(state.text().len())),
            dynamic.compute_many(FacetDependencies::document, |state| {
                Ok(vec![10 + state.text().len(), 20 + state.text().len()])
            }),
            dynamic.from_field(field.reader(), |value| *value),
        ]),
    )
    .unwrap();
    let append = [ChangeSpec {
        range: 1..1,
        insert: TextInput::Units(&[b'y' as u16]),
    }];
    for row in rows {
        let step = row["step"].as_str().unwrap();
        let effects = match step {
            "initial" | "edit" => vec![],
            "replace" => vec![slot.reconfigure(content(3, 4))],
            "remove" => vec![slot.reconfigure(Extension::default())],
            _ => unreachable!(),
        };
        if step != "initial" {
            state = state
                .prepare_transaction(&[TransactionSpec {
                    changes: (step == "edit").then_some(TransactionChanges::Specs(&append)),
                    effects: &effects,
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        }
        assert_eq!(
            json!({"step": step, "fixed": *state.facet(&fixed).unwrap(),
            "list": &*state.facet(&list).unwrap(), "observer": &*state.facet(&observer).unwrap(),
            "dynamic": &*state.facet(&dynamic).unwrap()}),
            row
        );
    }
}
