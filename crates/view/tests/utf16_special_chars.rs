use std::{fmt::Write, num::NonZeroUsize, ops::Range, sync::Arc};

use codemirror_state::utf16::{
    ChangeSpec, Compartment, EditorSelection, EditorState, Extension, PhraseMap, StateConfig, Text,
    TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::{
    decorations::{DecorationKind, ReplaceSpec},
    utf16::{
        EditorView, ViewMeasurements, Viewport,
        decorations::DecorationSet,
        special_chars::{
            SpecialCharWidget, highlight_special_chars, special_char_appearance,
            special_char_decorations, special_char_decorations_for_view,
        },
    },
};

#[test]
fn shared_ranges_keep_the_byte_stock_match_policy() {
    use codemirror_view::view::{Viewport, highlight_special_chars};

    // The previous byte matcher, including characters adjacent to its ranges.
    let previous = regex::Regex::new(concat!(
        r"[\x00-\x08\x0a-\x1f\x7f-\x9f\u{ad}\u{61c}\u{200b}\u{200e}\u{200f}",
        r"\u{2028}\u{2029}\u{202d}\u{202e}\u{2066}\u{2067}\u{2069}\u{feff}\u{fff9}-\u{fffc}]",
    ))
    .unwrap();
    let source: String = (0..=0xffff)
        .filter_map(char::from_u32)
        .filter(|&ch| ch != '\n')
        .collect();
    let text = codemirror_state::Text::new(&source);
    let set = highlight_special_chars(&text, &Viewport::complete(&text)).unwrap();
    let actual: Vec<_> = set.iter(0).map(|item| item.from..item.to).collect();
    let expected: Vec<_> = previous
        .find_iter(&source)
        .map(|item| item.range())
        .collect();
    assert_eq!(actual, expected);
}

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn view(input: TextInput<'_>, extensions: Extension) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(input, EditorSelection::single(0, 0), extensions).unwrap(),
    )
}

fn structured(lines: &[&[u16]], config: StateConfig) -> EditorView {
    let doc = Text::from_lines(lines).unwrap();
    view(
        TextInput::Text(&doc),
        Extension::group([highlight_special_chars(), config.into()]),
    )
}

fn layout(
    view: &mut EditorView,
    interval: Range<usize>,
    visible: impl IntoIterator<Item = Range<usize>>,
) {
    let viewport = Viewport::new(view.state().text(), interval, visible).unwrap();
    view.set_measured_layout(
        viewport,
        ViewMeasurements {
            scroller_size: [100., 60.],
            content_width: 80.,
            scale: [2., 1.],
            vertical_padding: [0., 0.],
            block_heights_changed: false,
            text_metrics_changed: false,
        },
    )
    .unwrap();
}

fn snapshot(view: &EditorView, name: &str, replace_tabs: bool) -> String {
    snapshot_set(view, name, &special_char_decorations(view, replace_tabs))
}

fn snapshot_set(view: &EditorView, name: &str, set: &DecorationSet<SpecialCharWidget>) -> String {
    let mut row = name.to_owned();
    for range in set.iter(0) {
        let DecorationKind::Replace {
            widget: Some(widget),
            spec,
        } = range.value.kind()
        else {
            panic!("expected an inline replacement");
        };
        assert_eq!(*spec, ReplaceSpec::default());
        write!(row, "\t{}:{}:", range.from, range.to).unwrap();
        match *widget {
            SpecialCharWidget::Tab { columns } => write!(row, "tab:{columns}").unwrap(),
            SpecialCharWidget::Character(special) => {
                let appearance = special_char_appearance(view.state(), special);
                write!(
                    row,
                    "char:{:x}:{:x}:",
                    special.character as u32, appearance.glyph as u32
                )
                .unwrap();
                for unit in appearance.description {
                    if (0x20..=0x7e).contains(&unit) {
                        row.push(char::from_u32(unit.into()).unwrap());
                    } else {
                        write!(row, "\\u{unit:04x}").unwrap();
                    }
                }
            }
        }
    }
    row
}

#[test]
fn pinned_stock_matches_and_appearance_at_exact_unit_offsets() {
    let mut rows = Vec::new();
    let tab_prefix = units("a\u{301}💩\t");
    let tabs = [
        &tab_prefix[..],
        &[0xd800],
        &units("x\u{200d}\t\t\n\t"),
        &[0xdc00, 9],
    ]
    .concat();
    let mut tab_view = structured(
        &[&tabs, &units("\t\tA\t")],
        StateConfig::default().with_tab_size(NonZeroUsize::new(4).unwrap()),
    );
    rows.push(snapshot(&tab_view, "tab-fallback", true));
    rows.push(snapshot(&tab_view, "native-tabs", false));
    layout(&mut tab_view, 3..10, std::iter::once(3..10));
    rows.push(snapshot(&tab_view, "tab-clipped-prefix", true));
    layout(&mut tab_view, 7..10, std::iter::once(7..10));
    rows.push(snapshot(&tab_view, "tab-offset-prefix", true));

    let inactive = view(
        TextInput::Units(&units("\0\t\u{200b}")),
        Extension::default(),
    );
    rows.push(snapshot(&inactive, "inactive", true));
    let stock = structured(
        &[
            &units("\0\x07\x08\n\x0b\r\x1b\x1f \x7f\u{9f}\u{ad}\u{61c}\u{200b}\u{200c}\u{200d}\u{200e}\u{200f}"),
            &[
                &units("\u{2028}\u{2029}\u{202a}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\u{feff}\u{fff8}\u{fff9}\u{fffa}\u{fffb}\u{fffc}\u{fffd}")[..],
                &[0xd800, 65, 0xdc00],
                &units("💩\x01"),
            ].concat(),
        ],
        StateConfig::default(),
    );
    rows.push(snapshot(&stock, "stock", false));
    let default_breaks = view(
        TextInput::Units(&units("A\r\n\0\r\x07\n\x1b")),
        highlight_special_chars(),
    );
    rows.push(snapshot(&default_breaks, "default-breaks", false));
    let literal_breaks = view(
        TextInput::Units(&units("A\r\n::\u{200b}\r:\n::\0")),
        Extension::group([
            highlight_special_chars(),
            StateConfig::default()
                .with_line_separator(&units("::"))
                .with_phrases(Arc::new(PhraseMap::from([(
                    units("Control character"),
                    vec![0xd800, 36, 33, 0xd83d, 0xdca9],
                )])))
                .into(),
        ]),
    );
    rows.push(snapshot(&literal_breaks, "literal-separator", false));

    let pair_text = units("\0💩\x07🔒\x08");
    let mut pairs = view(TextInput::Units(&pair_text), highlight_special_chars());
    layout(&mut pairs, 2..5, std::iter::once(2..5));
    rows.push(snapshot(&pairs, "pair-interiors", false));
    // Change only the enclosing interval: the same visible range now gets context.
    layout(&mut pairs, 0..7, std::iter::once(2..5));
    rows.push(snapshot(&pairs, "pair-with-context", false));
    layout(&mut pairs, 0..7, []);
    rows.push(snapshot(&pairs, "empty-visible", false));

    let mut folded = structured(
        &[
            &units("A\0B\x07C\x08D"),
            &units("q\0q"),
            &units("a\u{200b}b"),
        ],
        StateConfig::default(),
    );
    layout(&mut folded, 0..15, [2..3, 4..5, 12..13]);
    rows.push(snapshot(&folded, "merged-context-with-hidden-line", false));

    let mut long = vec![u16::from(b'x'); 2016];
    for pos in [4, 15, 1990, 2006] {
        long[pos..pos + 2].copy_from_slice(&[0xd83d, 0xdca9]);
    }
    for pos in [1, 2, 3, 6, 1004, 1005, 1006, 1007, 2005, 2008, 2009] {
        long[pos] = 0x1b;
    }
    let mut clipped = view(TextInput::Units(&long), highlight_special_chars());
    layout(&mut clipped, 0..long.len(), std::iter::once(1005..1007));
    rows.push(snapshot(&clipped, "context-1000-units", false));
    layout(&mut clipped, 0..long.len(), std::iter::once(1002..1009));
    rows.push(snapshot(&clipped, "context-exact-edges", false));

    let mut pinned: Vec<_> = include_str!("fixtures/utf16_special_chars.tsv")
        .lines()
        .filter(|line| !line.starts_with("cache-"))
        .collect();
    pinned.sort_unstable();
    rows.sort_unstable();
    for (actual, expected) in rows.iter().zip(&pinned) {
        assert_eq!(actual, expected);
    }
    assert_eq!(rows.len(), pinned.len());
}

#[test]
fn retained_tab_widgets_update_only_on_the_pinned_events() {
    let slot = Compartment::new();
    let tab_config = |size| StateConfig::default().with_tab_size(NonZeroUsize::new(size).unwrap());
    let mut view = view(
        TextInput::Units(&[0xd83d, 0xdca9, 9, 10, 0xd800, 9]),
        Extension::group([highlight_special_chars(), slot.of(tab_config(4))]),
    );
    let observe = |view: &EditorView, name| {
        snapshot_set(
            view,
            name,
            special_char_decorations_for_view(view, true).unwrap(),
        )
    };
    let mut rows = vec![observe(&view, "cache-initial")];
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(tab_config(8))],
        ..TransactionSpec::default()
    }])
    .unwrap();
    rows.push(observe(&view, "cache-tab-size"));
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(1, 1)),
        ..TransactionSpec::default()
    }])
    .unwrap();
    rows.push(observe(&view, "cache-selection"));
    let edit = |view: &mut EditorView, range, insert| {
        view.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                range,
                insert: TextInput::Units(insert),
            }])),
            ..TransactionSpec::default()
        }])
        .unwrap();
    };
    edit(&mut view, 0..1, &[97, 98]);
    rows.push(observe(&view, "cache-first-line-edit"));
    layout(&mut view, 5..7, std::iter::once(5..7));
    rows.push(observe(&view, "cache-moved"));
    edit(&mut view, 6..7, &[120]);
    rows.push(observe(&view, "cache-delete-tab"));
    let fresh = EditorView::new(view.state().clone());
    rows.push(observe(&fresh, "cache-fresh-view"));
    let expected: Vec<_> = include_str!("fixtures/utf16_special_chars.tsv")
        .lines()
        .filter(|line| line.starts_with("cache-"))
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn projection_tracks_accepted_edits_installation_and_phrase_resets() {
    let slot = Compartment::new();
    let phrases = Compartment::new();
    let tab_size = Compartment::new();
    let tab_config = |size| StateConfig::default().with_tab_size(NonZeroUsize::new(size).unwrap());
    let mut view = view(
        TextInput::Units(&units("💩\t")),
        Extension::group([
            slot.of(Extension::default()),
            phrases.of(Extension::default()),
            tab_size.of(tab_config(4)),
        ]),
    );
    assert_eq!(snapshot(&view, "", true), "");
    let stock = highlight_special_chars();
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(Extension::group([stock.clone(), stock]))],
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert_eq!(snapshot(&view, "", true), "\t2:3:tab:3");
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: 1..1,
            insert: TextInput::Units(&[0]),
        }])),
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert_eq!(view.state().text().to_units(), [0xd83d, 0, 0xdca9, 9]);
    assert_eq!(
        snapshot(&view, "", true),
        "\t1:2:char:0:2400:Control character null\t3:4:tab:1"
    );
    view.dispatch(&[TransactionSpec {
        effects: &[tab_size.reconfigure(tab_config(8))],
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert!(snapshot(&view, "", true).ends_with("\t3:4:tab:5"));
    let reset = view
        .dispatch(&[TransactionSpec {
            effects: &[
                phrases.reconfigure(StateConfig::default().with_phrases(Arc::new(
                    PhraseMap::from([(units("Control character"), units("Control"))]),
                ))),
            ],
            ..TransactionSpec::default()
        }])
        .unwrap();
    assert!(reset.view_reset());
    assert_eq!(
        snapshot(&view, "", true),
        "\t1:2:char:0:2400:Control null\t3:4:tab:5"
    );
    view.dispatch(&[TransactionSpec {
        effects: &[slot.reconfigure(Extension::default())],
        ..TransactionSpec::default()
    }])
    .unwrap();
    assert_eq!(snapshot(&view, "", true), "");
}
