//! Cases checked by submitting the actual `gotoLine` dialog in scratch against
//! `@codemirror/search` 6.7.3, state 6.7.6, and view 6.44.0. On success it
//! emits one collapsed cursor and a centered scroll effect at the same UTF-16
//! position. On failure it only closes the dialog. Expected offsets below are
//! native UTF-8 bytes; a split surrogate pair snaps to the scalar start.

use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, READ_ONLY, SelectionRange, Text,
    Transaction,
    language::line_projection::editor_line_extension,
    search,
    view::{SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget},
};

use serde_json::Value;

const SOURCE: &str = "zero\nA🦀é\tX\n\nlast\n";
const HEAD: usize = 18;

#[test]
fn editor_snapshot_resolves_projected_lines_like_the_pinned_dialog() {
    for line in include_str!("fixtures/search_goto_line_projected_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let byte = |key: &str| usize::try_from(row[key].as_u64().unwrap()).unwrap();
        let source = row["source"].as_str().unwrap();
        let extensions = Extension::group([
            row["separator"]
                .as_str()
                .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.into())),
            editor_line_extension(),
        ]);
        let anchor = byte("anchor");
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(anchor, anchor)),
            extensions,
        )
        .unwrap();
        let submitted = search::goto_line_transaction(&state, row["input"].as_str().unwrap());
        if row["scroll"].is_null() {
            assert!(submitted.is_none(), "{}", row["name"]);
            assert_eq!(anchor, byte("head"));
        } else {
            let tx = submitted.unwrap();
            let head = byte("head");
            assert_eq!(
                tx.selection(),
                Some(&EditorSelection::single(head, head)),
                "{}",
                row["name"]
            );
            let scroll = tx
                .effects()
                .iter()
                .find_map(|effect| effect.get(&SCROLL_INTO_VIEW))
                .unwrap();
            assert_eq!(
                scroll,
                &ScrollTarget {
                    y: ScrollStrategy::Center,
                    ..ScrollTarget::at(head)
                }
            );
            assert_eq!(row["scroll"], "center");
        }
        assert_eq!(state.text().as_str(), source);
    }
}

#[test]
fn edited_dialog_submits_opening_unit_offset_in_current_coordinates() {
    use codemirror_rs::view::panels::get_dialog;
    use codemirror_rs::{Change, ChangeSet, utf16};
    let native_byte = |s: &str, mut pos: usize| {
        for (at, ch) in s.char_indices() {
            if pos < ch.len_utf16() {
                return at;
            }
            pos -= ch.len_utf16();
        }
        assert_eq!(pos, 0);
        s.len()
    };
    let unit_state = |s: &str, head| {
        utf16::EditorState::new(
            utf16::Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap(),
            utf16::EditorSelection::single(head, head),
        )
        .unwrap()
    };
    let mut count = 0;
    for row in include_str!("../host-probes/x11/search/package-audit.txt").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        if row[0] != "edited goto" {
            continue;
        }
        let [old, input, new] = [1, 3, 4].map(|i| row[i].as_str().unwrap());
        let head = row[2].as_u64().unwrap() as usize;
        let end = row[5].as_u64().unwrap() as usize;
        let start = native_byte(old, head);
        let mut state = EditorState::new(old);
        state
            .update(Transaction::default().with_selection(EditorSelection::single(start, start)))
            .unwrap();
        let search::OpenGotoLine::Open(dialog, tx) = search::open_goto_line(&state) else {
            panic!("expected dialog")
        };
        state.update(tx).unwrap();
        state
            .update(
                Transaction::new(ChangeSet::single(Change::new(0..old.len(), new)).unwrap())
                    .with_selection(EditorSelection::single(0, 0)),
            )
            .unwrap();
        let tx = dialog.finish(&state, Some(input)).unwrap();
        let scroll = tx.effects().iter().find_map(|e| e.get(&SCROLL_INTO_VIEW));
        let now = unit_state(new, 0);
        let plan = search::utf16::goto_line_in(&unit_state(old, head), &now, input).unwrap();
        if row[6].as_array().unwrap().is_empty() {
            assert!(scroll.is_none());
            assert!(plan.is_none());
        } else {
            assert_eq!(row[6], serde_json::json!([[end, "center"]]));
            assert_eq!(
                scroll.unwrap(),
                &ScrollTarget {
                    y: ScrollStrategy::Center,
                    ..ScrollTarget::at(native_byte(new, end))
                }
            );
            let applied = plan.unwrap().apply(&now).unwrap();
            let reveal = applied
                .effects
                .iter()
                .find_map(|e| e.get(&search::utf16::SEARCH_REVEAL))
                .unwrap();
            assert_eq!(reveal.y, ScrollStrategy::Center);
            assert_eq!(reveal.range.head(), end);
            assert_eq!(applied.state.selection().main().head(), end);
        }
        state.update(tx).unwrap();
        assert_eq!(state.selection().main().head(), native_byte(new, end));
        assert_eq!(row[7], get_dialog(&state, "cm-goto-line").is_none());
        count += 1;
    }
    assert_eq!(count, 3);
}

#[test]
fn resolves_absolute_relative_and_optional_line_input() {
    let text = Text::new(SOURCE);
    for (input, expected) in [
        ("", 16),
        ("+", 16),
        ("-", 16),
        ("%", 16),
        ("+%", 16),
        ("-%", 16),
        (":0", 16),
        (":2", 18),
        ("+:2", 18),
        ("-:2%", 18),
        ("2", 5),
        ("0002:0003", 10),
        ("0:9", 4),
        ("999", 21),
        ("3:100", 15),
        ("5:9", 21),
        ("+0", 16),
        ("-0", 16),
        ("+1", 21),
        ("-1", 15),
        ("+999", 21),
        ("-999", 0),
    ] {
        assert_eq!(
            search::goto_line(&text, HEAD, input),
            Some(expected),
            "{input:?}"
        );
    }
}

#[test]
fn rounds_percentages_with_the_upstream_operation_order() {
    let text = Text::new(SOURCE);
    for (input, expected) in [
        ("0%", 0),
        ("29%", 0),
        ("30%", 5),
        ("49%", 5),
        ("50%", 15),
        ("90%", 21),
        ("200%", 21),
        ("+10%", 21),
        ("-10%", 16),
        ("+0%", 16),
        ("-0%", 16),
        ("+200%", 21),
        ("-200%", 0),
        ("30:2%", 6),
        ("-40:2%", 6),
    ] {
        assert_eq!(
            search::goto_line(&text, HEAD, input),
            Some(expected),
            "{input:?}"
        );
    }

    // In binary floating-point, 50 * (29 / 100) is just below 14.5.
    let fifty = Text::new("x\n".repeat(49) + "x");
    assert_eq!(search::goto_line(&fifty, 0, "29%"), Some(26));
    assert_eq!(search::goto_line(&fifty, 0, "31%"), Some(30));
    let ten = Text::new("x\n".repeat(9) + "x");
    assert_eq!(search::goto_line(&ten, 4, "+5%"), Some(6));
    assert_eq!(search::goto_line(&ten, 4, "-5%"), Some(4));
    assert_eq!(search::goto_line(&ten, 4, "+25:1%"), Some(11));
}

#[test]
fn handles_decimal_overflow_without_rejecting_valid_input() {
    let text = Text::new(SOURCE);
    let huge = "9".repeat(400);
    for (input, expected) in [
        (format!("{}2", "0".repeat(500)), 5),
        (huge.clone(), 21),
        (format!("-{huge}%"), 0),
        (format!("2:{huge}"), 14),
    ] {
        assert_eq!(search::goto_line(&text, HEAD, &input), Some(expected));
    }
}

#[test]
fn rejects_invalid_raw_input_and_heads() {
    let text = Text::new(SOURCE);
    for input in [
        " 2",
        "2 ",
        "\t2",
        "2\r",
        "2\n",
        "2\r\n",
        "2\u{2028}",
        "2\u{2029}",
        "2\r\n:2",
        "１２",
        "٢",
        "−2",
        "1.5",
        "2:1.5",
        "2:-1",
        "2:+1",
        "2:",
        "2%:1",
        ":",
        ":%",
        "++2",
        "5%%",
        "1e2",
        "0x2",
        "NaN",
        "Infinity",
    ] {
        assert_eq!(search::goto_line(&text, HEAD, input), None, "{input:?}");
    }
    assert_eq!(search::goto_line(&text, 7, "2"), None);
    assert_eq!(search::goto_line(&text, text.len() + 1, "2"), None);
}

#[test]
fn counts_utf16_columns_and_clamps_to_native_line_bounds() {
    let text = Text::new(SOURCE);
    // The upstream cursor is at UTF-16 offsets 5 through 11. Offset 7
    // splits 🦀, so its UTF-8 result is the same as for offset 6.
    for (input, expected) in [
        ("2:0", 5),
        ("2:1", 6),
        ("2:2", 6),
        ("2:3", 10),
        ("2:4", 12),
        ("2:5", 13),
        ("2:6", 14),
        ("2:7", 14),
    ] {
        assert_eq!(
            search::goto_line(&text, HEAD, input),
            Some(expected),
            "{input:?}"
        );
    }

    let graphemes = Text::new("éa\u{301}\t👩‍👩");
    assert_eq!(search::goto_line(&graphemes, 0, ":2"), Some(3));
    assert_eq!(search::goto_line(&graphemes, 0, ":5"), Some(6));
    assert_eq!(search::goto_line(&graphemes, 0, ":7"), Some(13));
    let crlf = Text::new("a\r\nb");
    assert_eq!(search::goto_line(&crlf, 2, ":9"), Some(1));
    assert_eq!(search::goto_line(&crlf, 0, "2:1"), Some(4));
    // Native Text keeps a lone CR in the line, unlike upstream's default
    // string-to-document conversion.
    let lone_cr = Text::new("a\rb\nc");
    assert_eq!(search::goto_line(&lone_cr, 0, "1:2"), Some(2));
    assert_eq!(search::goto_line(&Text::default(), 0, "999:999"), Some(0));
}

#[test]
fn dialog_origin_uses_the_saved_primary_head_and_result_is_a_valid_cursor() {
    let mut editor = EditorState::with_extensions(SOURCE, READ_ONLY.of(true)).unwrap();
    let selection = EditorSelection::new(
        vec![SelectionRange::new(1, 1), SelectionRange::new(21, HEAD)],
        1,
    )
    .unwrap();
    editor
        .update(Transaction::default().with_selection(selection))
        .unwrap();
    let snapshot = editor.clone();
    editor
        .update(Transaction::default().with_selection(EditorSelection::single(1, 1)))
        .unwrap();

    let tx = search::goto_line_transaction(&snapshot, "-2:2").unwrap();
    assert!(tx.changes().is_empty());
    assert_eq!(tx.user_event(), None);
    assert!(!tx.scroll_into_view());
    assert_eq!(tx.effects().len(), 1);
    assert_eq!(
        tx.effects()[0].get(&SCROLL_INTO_VIEW),
        Some(&ScrollTarget {
            y: ScrollStrategy::Center,
            ..ScrollTarget::at(6)
        })
    );
    assert!(search::goto_line_transaction(&snapshot, "2:").is_none());
    editor.update(tx).unwrap();
    assert_eq!(editor.text(), snapshot.text());
    assert_eq!(editor.selection(), &EditorSelection::single(6, 6));
}
