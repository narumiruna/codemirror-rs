use std::{sync::Arc, time::Duration};

use codemirror_rs::{
    Precedence,
    language::{HighlightProperties, HighlightTag},
    language_data::json_language,
    utf16::{
        EditorSelection, EditorState, Extension, SelectionRange, StateConfig, Text, TextInput,
        TransactionSpec,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        history::HISTORY_FIELD,
        language::{
            BracketMatchingOptions, bracket_decorations, bracket_matching, fold_gutter_projection,
            folded_ranges, plan_fold_gutter_click,
        },
        search::{SelectionMatchConfig, selection_match_decorations, selection_match_extension},
        setup::basic_setup,
        theme_one_dark::highlighting_for_context,
        view::{
            EditorView,
            active_lines::active_line_decorations,
            drop_cursor::{drop_cursor_position, set_drop_cursor},
            events::{HistoryInput, HostEvent},
            keymap::{KeyEvent, KeyModifiers, KeyPlatform, keymap_inputs},
            line_numbers::{LineNumberConfig, line_number_projection, line_numbers},
            selection_layers::{
                DrawSelectionOptions, draw_selection, get_draw_selection_config, layer_metadata,
            },
            special_chars::{SpecialCharWidget, special_char_appearance, special_char_decorations},
        },
    },
};
use serde_json::{Value, json};

fn fixture(name: &str) -> Value {
    include_str!("fixtures/utf16_basic_setup.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("missing fixture step {name}"))
}

fn carets(heads: &[usize], main: usize) -> EditorSelection {
    EditorSelection::new(
        heads
            .iter()
            .map(|&pos| SelectionRange::new(pos, pos))
            .collect(),
        main,
    )
    .unwrap()
}

fn selection(state: &EditorState) -> Value {
    serde_json::from_str(&state.selection().to_json()).unwrap()
}

fn label(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

#[test]
fn basic_setup_projects_pinned_gutters_and_marks_with_layered_options() {
    let doc = Text::from_json(
        r#"["{","  \"key\": \"\ud83d\ude00\ud800\u200b\",","  \"other\": \"key\"","}"]"#,
    )
    .unwrap();
    let head = doc.line(3).unwrap().range.start + 13;
    let options = Extension::group([
        line_numbers(LineNumberConfig {
            format_number: Some(Arc::new(|n, _| format!("#{n}").encode_utf16().collect())),
        }),
        draw_selection(DrawSelectionOptions {
            cursor_blink_rate: Some(700),
            draw_range_cursor: Some(true),
            ..Default::default()
        }),
        bracket_matching(BracketMatchingOptions {
            after_cursor: Some(false),
            ..Default::default()
        }),
        selection_match_extension(SelectionMatchConfig {
            highlight_word_around_cursor: Some(true),
            ..Default::default()
        }),
    ]);
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        carets(&[1, head], 1),
        Extension::group([
            basic_setup().with_precedence(Precedence::Low),
            json_language().utf16_extension(),
            basic_setup(),
            StateConfig::new(&[], false).into(),
            options.with_precedence(Precedence::Low),
        ]),
    )
    .unwrap();
    // Repeated installation preserves the completion group and the one preset group.
    assert_eq!(keymap_inputs(&state).unwrap().len(), 2);
    let mut view = EditorView::new(state);
    for name in [
        "multiple",
        "selection-matches",
        "before-bracket",
        "fold",
        "unfold",
    ] {
        let row = fixture(name);
        match name {
            "multiple" => {
                let specials: Vec<_> = special_char_decorations(&view, false)
                    .iter(0)
                    .map(|entry| {
                        let Some(SpecialCharWidget::Character(special)) =
                            entry.value.widget_value()
                        else {
                            panic!("expected control glyph");
                        };
                        label(&special_char_appearance(view.state(), *special).description)
                    })
                    .collect();
                assert_eq!(json!(specials), row["specials"]);
            }
            "selection-matches" | "before-bracket" => {
                let pos = if name == "selection-matches" { head } else { 0 };
                view.dispatch(&[TransactionSpec {
                    selection: Some(&EditorSelection::single(pos, pos)),
                    ..Default::default()
                }])
                .unwrap();
            }
            "fold" | "unfold" => {
                // Supply the hit-tested block, not the original logical line
                // when it now includes the folded content and closing brace.
                let block = if name == "fold" {
                    doc.line(1).unwrap().range
                } else {
                    0..doc.len()
                };
                let plan = plan_fold_gutter_click(view.state(), block)
                    .unwrap()
                    .unwrap();
                view.dispatch(&[plan.as_spec()]).unwrap();
            }
            _ => panic!("unknown layout step {name}"),
        }
        let state = view.state();
        let folds: Vec<_> = folded_ranges(state)
            .iter(0)
            .map(|fold| [fold.from, fold.to])
            .collect();
        let lines = 1..=if name == "fold" { 1 } else { doc.line_count() };
        let numbers = line_number_projection(state, lines.clone())
            .unwrap()
            .unwrap();
        let number_rows: Vec<_> = numbers
            .rows
            .iter()
            .map(|row| {
                let text = label(row.markers[0].content.as_ref().unwrap());
                let active = row
                    .markers
                    .iter()
                    .any(|m| m.element_class == "cm-activeLineGutter");
                (text, active)
            })
            .collect();
        let gutter = fold_gutter_projection(state, lines).unwrap().unwrap();
        let fold_rows: Vec<_> = gutter
            .rows
            .iter()
            .map(|row| {
                (
                    label(&row.marker.text),
                    label(row.marker.title.as_ref().unwrap()),
                )
            })
            .collect();
        let active: Vec<_> =
            active_line_decorations(state, |pos| doc.line_at(pos).map(|line| line.range.start))
                .unwrap()
                .iter(0)
                .map(|mark| mark.from)
                .collect();
        let visible = 0..doc.len();
        let matches: Vec<_> = selection_match_decorations(state, std::slice::from_ref(&visible))
            .unwrap()
            .into_iter()
            .map(|mark| (mark.range.start, mark.range.end, mark.main))
            .collect();
        let brackets: Vec<_> = bracket_decorations(&view)
            .unwrap()
            .iter(0)
            .map(|mark| [mark.from, mark.to])
            .collect();
        let draw = get_draw_selection_config(state);
        let layers: Vec<_> = layer_metadata(state)
            .into_iter()
            .map(|l| l.config.class)
            .collect();
        let fallback = highlighting_for_context(state, &[HighlightTag::new("keyword")], None)
            != HighlightProperties::EMPTY;
        assert_eq!(selection(state), row["selection"], "{name}");
        assert_eq!(json!(folds), row["folds"], "{name}");
        assert_eq!(
            json!({"spacer": label(&numbers.spacer), "rows": number_rows}),
            row["numbers"],
            "{name}"
        );
        assert_eq!(
            json!({"spacer": label(&gutter.spacer.text), "rows": fold_rows}),
            row["fold"],
            "{name}"
        );
        assert_eq!(json!(active), row["active"], "{name}");
        assert_eq!(json!(matches), row["matches"], "{name}");
        assert_eq!(json!(brackets), row["brackets"], "{name}");
        assert_eq!(json!(layers), row["layers"], "{name}");
        assert_eq!(json!(fallback), row["fallback"], "{name}");
        assert_eq!(
            json!({"cursorBlinkRate": draw.cursor_blink_rate, "drawRangeCursor": draw.draw_range_cursor,
            "iosSelectionHandles": draw.ios_selection_handles}),
            row["draw"],
            "{name}"
        );
    }
}

#[test]
fn basic_setup_routes_typed_pairs_and_indentation_through_history() {
    for name in ["pair", "indent"] {
        let row = fixture(name);
        let (source, key) = match name {
            "pair" => (r#"["\ud800\ud83d\ude00","","\udc00",""]"#, b'['),
            "indent" => (r#"["[","  \"\ud800\ud83d\ude00\"","      "]"#, b']'),
            _ => panic!("unknown input case {name}"),
        };
        let doc = Text::from_json(source).unwrap();
        let (selection, language) = if name == "pair" {
            (carets(&[4, doc.len()], 0), Extension::default())
        } else {
            (carets(&[doc.len()], 0), json_language().utf16_extension())
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            selection,
            Extension::group([basic_setup(), basic_setup(), language]),
        )
        .unwrap();
        let mut view = EditorView::new(state);
        let mut steps = vec![input_snapshot(&view)];
        let range = view.state().selection().main().from()..view.state().selection().main().to();
        let insert = Text::from_lines(&[&[u16::from(key)]]).unwrap();
        view.apply_input(range, &insert, None).unwrap().unwrap();
        steps.push(input_snapshot(&view));
        let mut undo = HostEvent::new("beforeinput", &HistoryInput::Undo, true, false);
        assert!(view.run_host_event(&mut undo, |_| false), "{name}");
        assert_eq!(json!(undo.default_prevented()), row["prevented"], "{name}");
        steps.push(input_snapshot(&view));
        let redo = KeyEvent::from_legacy_key_code(
            Some("y"),
            89,
            KeyModifiers {
                control: true,
                ..Default::default()
            },
            KeyPlatform::Linux,
        );
        let result = CommandKeyDispatcher::new(KeyPlatform::Linux)
            .dispatch(
                &mut view,
                "editor",
                redo,
                Duration::from_secs(1),
                CommandGeometry::default(),
            )
            .unwrap();
        assert_eq!(json!(result.key.handled), row["handled"], "{name}");
        steps.push(input_snapshot(&view));
        assert_eq!(json!(steps), row["steps"], "{name}");
    }
}

fn input_snapshot(view: &EditorView) -> Value {
    let state = view.state();
    let history = state.field(&HISTORY_FIELD).unwrap().unwrap();
    json!({"lines": state.text().to_lines(), "selection": selection(state),
        "history": [history.undo_depth(), history.redo_depth()]})
}

#[test]
fn basic_setup_tracks_a_host_drop_target_inside_a_surrogate_pair() {
    let doc = Text::from_json(r#"["😀"]"#).unwrap();
    let state =
        EditorState::new_with_extensions(TextInput::Text(&doc), carets(&[0], 0), basic_setup())
            .unwrap();
    let mut view = EditorView::new(state);
    let effect = set_drop_cursor(view.state(), Some(1)).unwrap().unwrap();
    view.dispatch(&[TransactionSpec {
        effects: &[effect],
        ..Default::default()
    }])
    .unwrap();
    assert_eq!(drop_cursor_position(view.state()), Some(1));
}
