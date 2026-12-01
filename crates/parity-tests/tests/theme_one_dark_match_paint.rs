//! Match paint measured in Chromium with the SHA-512-verified One Dark 6.1.3
//! tarball and its pinned dependencies. The browser measures emitted CSS on
//! marks. The native replay tests the resolved properties, not host rendering.

use std::collections::BTreeMap;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
    Transaction,
    language::HighlightTag,
    theme_one_dark::{
        Color, MatchOutline, MatchPaint, MatchPaintRole, ONE_DARK_THEME, Stroke,
        editor_surface_colors, highlighting_for, match_paint, one_dark_highlighting,
        one_dark_theme, override_match_paint, view_style,
    },
    view::EditorView,
};
use serde_json::Value;

const ROLES: [(&str, MatchPaintRole); 7] = {
    use MatchPaintRole::*;
    [
        ("search", SearchMatch),
        ("selectedSearch", SelectedSearchMatch),
        ("selection", SelectionMatch),
        ("matching", MatchingBracket),
        ("nonmatching", NonmatchingBracket),
        ("focusedMatching", FocusedMatchingBracket),
        ("focusedNonmatching", FocusedNonmatchingBracket),
    ]
};

fn color(value: &Value) -> Color {
    Color::from_rgba32(u32::from_str_radix(value.as_str().unwrap(), 16).unwrap())
}

fn outline(value: &Value) -> MatchOutline {
    if value.is_null() {
        MatchOutline::Hidden
    } else {
        MatchOutline::Solid(Stroke {
            width_px: value[0].as_u64().unwrap().try_into().unwrap(),
            color: color(&value[1]),
        })
    }
}

fn host_layers(fixture: &Value) -> BTreeMap<&str, Extension> {
    fixture["hostLayers"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, rules)| {
            let layer = Extension::group(rules.as_object().unwrap().iter().map(|(key, paint)| {
                let role = ROLES.iter().find(|(name, _)| name == key).unwrap().1;
                override_match_paint(
                    role,
                    MatchPaint {
                        background: paint.get("background").map(color),
                        outline: paint.get("outline").map(outline),
                    },
                )
            }));
            (name.as_str(), layer)
        })
        .collect()
}

#[test]
fn match_paint_cascade_matches_pinned_chromium() {
    let mut rows = include_str!("fixtures/one_dark_match_paint_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let fixture = rows.next().unwrap();
    assert_eq!(rows.clone().count(), 15);
    let source = fixture["source"].as_str().unwrap();
    let peer = EditorState::new(source);
    let selection = EditorSelection::from_utf16_json(&fixture["selection"], peer.text()).unwrap();
    let mut layers = host_layers(&fixture);
    layers.insert("theme", one_dark_theme());
    let slot = Compartment::new();
    let initial_source = format!("{source}!");
    let state = EditorState::with_extensions(
        initial_source.as_str(),
        Extension::group([slot.of(Extension::default()), one_dark_highlighting()]),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    view.set_selection(selection.clone()).unwrap();
    view.update(
        Transaction::new(
            ChangeSet::single(Change::new(source.len()..initial_source.len(), "")).unwrap(),
        ),
        (),
        |_| (None, ()),
    )
    .unwrap();
    let baseline = (view.revision(), view.undo_depth(), view.redo_depth());
    assert_eq!(baseline, (1, 1, 0));

    let mut snapshot = None;
    for (index, row) in rows.enumerate() {
        let name = row["name"].as_str().unwrap();
        let focused = index % 2 == 0;
        view.set_focus(focused, ()).unwrap();
        let config = Extension::group(row["layers"].as_array().unwrap().iter().map(|layer| {
            let layer = layer.as_str().unwrap();
            if let Some((id, level)) = layer.split_once(':') {
                let precedence = match level {
                    "high" => Precedence::High,
                    "low" => Precedence::Low,
                    _ => panic!("unknown precedence {level}"),
                };
                layers[id].clone().with_precedence(precedence)
            } else {
                layers[layer].clone()
            }
        }));
        view.update(
            Transaction::default().with_effects([slot.reconfigure(config)]),
            (),
            |_| (None, ()),
        )
        .unwrap();

        let state = view.state();
        for (key, role) in ROLES {
            let actual = match_paint(state, role);
            let expected = &row["marks"][key];
            // CSS reports transparent and no outline even when no declaration
            // exists. Do not conflate an unset native property with a reset.
            assert_eq!(
                actual.background.unwrap_or(Color::from_rgba32(0)),
                color(&expected["background"]),
                "{name}: {key} background"
            );
            assert_eq!(
                actual.outline.unwrap_or(MatchOutline::Hidden),
                outline(&expected["outline"]),
                "{name}: {key} outline"
            );
            assert_eq!(match_paint(&peer, role), MatchPaint::default());
        }
        match name {
            "bare" | "removed" => {
                for (_, role) in ROLES {
                    assert_eq!(match_paint(state, role), MatchPaint::default(), "{name}");
                }
            }
            "explicitResets" => snapshot = Some(state.clone()),
            _ => {}
        }
        let dark = row["dark"].as_bool().unwrap();
        assert_eq!(view_style(state), dark.then_some(&ONE_DARK_THEME), "{name}");
        assert_eq!(
            editor_surface_colors(state).background,
            dark.then(|| color(&row["root"])),
            "{name}"
        );
        assert_eq!(
            highlighting_for(state, &[HighlightTag::new("keyword")], None).foreground,
            Some(color(&row["keyword"])),
            "{name}"
        );
        assert_eq!(state.text().as_str(), source, "{name}");
        assert_eq!(state.selection(), &selection, "{name}");
        assert_eq!(view.focused(), focused, "{name}");
        assert_eq!(
            (view.revision(), view.undo_depth(), view.redo_depth()),
            baseline,
            "{name}"
        );
    }

    // The old snapshot still contains explicit declarations. They are not
    // confused with the absent values on the live state after removal.
    let snapshot = snapshot.unwrap();
    use MatchPaintRole::{FocusedNonmatchingBracket, SelectedSearchMatch, SelectionMatch};
    for role in [SelectedSearchMatch, FocusedNonmatchingBracket] {
        assert_eq!(
            match_paint(&snapshot, role).outline,
            Some(MatchOutline::Hidden)
        );
    }
    assert_eq!(
        match_paint(&snapshot, SelectionMatch).background,
        Some(Color::from_rgba32(0))
    );
    assert_eq!(view.undo(), Some(()));
    assert_eq!(view.state().text().as_str(), initial_source);
    assert_eq!(view.redo(), Some(()));
    assert_eq!(view.state().text().as_str(), source);
}
