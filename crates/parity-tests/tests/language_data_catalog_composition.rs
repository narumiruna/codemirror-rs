use std::{collections::BTreeMap, sync::Arc};

use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, Transaction,
    autocomplete::session::{LanguageCompletionSources, SourceId, StateCompletionSource},
    language_data::{
        CatalogLanguageExt, LANGUAGES, NativeLanguageSupport, attached_language_snapshot,
    },
};
use futures_util::FutureExt as _;
use serde_json::Value;

fn load(name: &str) -> Arc<NativeLanguageSupport> {
    LANGUAGES
        .iter()
        .find(|entry| entry.name == name)
        .unwrap()
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap()
}

fn callbacks(state: &EditorState, at: usize) -> Vec<StateCompletionSource> {
    state.language_data_at("autocomplete", at, Assoc::Before)
}

fn class_of(
    classes: &BTreeMap<usize, StateCompletionSource>,
    source: &StateCompletionSource,
) -> Option<usize> {
    classes
        .iter()
        .find_map(|(&class, candidate)| Arc::ptr_eq(source, candidate).then_some(class))
}

fn unique<T: Copy + PartialEq>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut unique = Vec::new();
    for item in items {
        if !unique.contains(&item) {
            unique.push(item);
        }
    }
    unique
}

#[derive(Default)]
struct Effective {
    registry: LanguageCompletionSources,
    ids: BTreeMap<usize, SourceId>,
}

impl Effective {
    fn check(&mut self, state: &EditorState, at: usize, raw: &[usize], label: &str) {
        // The raw lookup keeps separate registrations of a shared callable.
        // The native registry uses its first occurrence as the effective slot.
        let expected = unique(raw.iter().copied());
        self.registry.refresh(state, at);
        let actual: Vec<_> = self.registry.source_ids().collect();
        assert_eq!(
            actual.len(),
            expected.len(),
            "{label}: effective classes {expected:?}, IDs {actual:?}"
        );
        assert_eq!(
            unique(actual.iter().copied()),
            actual,
            "{label}: duplicate effective IDs"
        );
        // In particular, switching between the forward and reverse pair retains
        // every class. Its ID must move with the callable, not stay in its slot.
        for (&class, &id) in expected.iter().zip(&actual) {
            if let Some(previous) = self.ids.get(&class) {
                assert_eq!(*previous, id, "{label}: effective class {class}");
            }
        }
        self.ids = expected.into_iter().zip(actual).collect();
    }
}

#[test]
fn composed_stock_support_preserves_callable_identity_and_order() {
    let mut classes = BTreeMap::new();
    for line in include_str!("fixtures/language_data_catalog_composition.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let root = row["root"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let probes: Vec<(String, usize)> = serde_json::from_value(row["probes"].clone()).unwrap();
        let isolated: BTreeMap<String, Vec<Vec<usize>>> =
            serde_json::from_value(row["isolated"].clone()).unwrap();
        let groups: BTreeMap<_, _> = isolated
            .keys()
            .map(|name| (name.as_str(), load(name).support_extension().unwrap()))
            .collect();
        let slot = Compartment::new();
        let bare = EditorState::with_extensions(
            doc,
            Extension::group([
                load(root).language_extension().unwrap(),
                slot.of(Extension::default()),
            ]),
        )
        .unwrap();
        let tree = attached_language_snapshot(&bare).unwrap();
        let install = |state: &mut EditorState, order: &[&str]| {
            let group = Extension::group(order.iter().map(|name| groups[name].clone()));
            state
                .update(Transaction::default().with_effects([slot.reconfigure(group)]))
                .unwrap();
            assert!(
                Arc::ptr_eq(&tree, &attached_language_snapshot(state).unwrap()),
                "{root} / {order:?} changed the tree"
            );
        };
        for (_, at) in &probes {
            assert!(callbacks(&bare, *at).is_empty(), "bare {root} at {at}");
        }
        // Bind each oracle class to the actual Arc in an isolated installation.
        // Keep these bindings across roots, so the mounted and standalone JS
        // traces must use the same callables where the pin does.
        for (name, expected) in &isolated {
            assert_eq!(expected.len(), probes.len(), "{root} / {name}");
            let mut state = bare.clone();
            install(&mut state, &[name]);
            for ((probe, at), expected) in probes.iter().zip(expected) {
                let label = format!("{root} / {name} / {probe}");
                let actual = callbacks(&state, *at);
                assert_eq!(
                    actual.len(),
                    expected.len(),
                    "{label}: expected classes {expected:?}"
                );
                for (source, &class) in actual.into_iter().zip(expected) {
                    let previous = class_of(&classes, &source);
                    if previous.is_some() || classes.contains_key(&class) {
                        assert_eq!(previous, Some(class), "{label}: isolated callable identity");
                    } else {
                        classes.insert(class, source);
                    }
                }
            }
        }
        let names: Vec<_> = groups.keys().copied().collect();
        for (i, &a) in names.iter().enumerate() {
            for &b in &names[i + 1..] {
                let mut state = bare.clone();
                let mut effective: Vec<_> = probes.iter().map(|_| Effective::default()).collect();
                for order in [
                    &[a][..],
                    &[a, b],
                    &[a, b, a, b],
                    &[b, a],
                    &[b, a, b, a],
                    &[b],
                    &[],
                    &[a, b],
                ] {
                    install(&mut state, order);
                    for (i, ((probe, at), effective)) in
                        probes.iter().zip(&mut effective).enumerate()
                    {
                        let label = format!("{root} / {order:?} / {probe}");
                        let expected: Vec<_> = unique(order.iter().copied())
                            .into_iter()
                            .flat_map(|name| isolated[name][i].iter().copied())
                            .collect();
                        let actual: Vec<_> = callbacks(&state, *at)
                            .iter()
                            .map(|source| {
                                class_of(&classes, source)
                                    .unwrap_or_else(|| panic!("{label}: unknown callable"))
                            })
                            .collect();
                        assert_eq!(actual, expected, "{label}: raw callable classes");
                        effective.check(&state, *at, &expected, &label);
                    }
                }
            }
        }
    }
}
