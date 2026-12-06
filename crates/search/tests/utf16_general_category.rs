use codemirror_search::{
    SearchOptions,
    utf16::{QueryCommand, RegExpCursor, RegExpMatch, SearchQuery},
};
use codemirror_state::utf16::{EditorSelection, EditorState, StateConfig, Text, TextInput};

const FIXTURE: &str = include_str!("fixtures/utf16_general_category.tsv");

fn rows(kind: &str) -> impl Iterator<Item = Vec<&'static str>> {
    FIXTURE
        .lines()
        .filter_map(move |row| row.strip_prefix(kind)?.strip_prefix('\t'))
        .map(|row| row.split('\t').collect())
}

fn units(text: &str) -> Vec<u16> {
    text.split(',')
        .filter(|part| !part.is_empty())
        .map(|part| u16::from_str_radix(part, 16).unwrap())
        .collect()
}

fn lines(text: &str) -> Vec<Vec<u16>> {
    text.split('/').map(units).collect()
}

fn document(wire: &str) -> Text {
    Text::from_lines(&lines(wire).iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn position(value: &str) -> usize {
    value.parse().unwrap()
}

#[test]
fn category_aliases_and_complements_match_pinned_cursors() {
    let probe = document(rows("probe").next().unwrap()[0]);
    for row in rows("audit") {
        let [pattern, flags, count, hash] = row[..] else {
            panic!("invalid audit row: {row:?}");
        };
        let source: Vec<_> = pattern.encode_utf16().collect();
        let cursor = RegExpCursor::in_range(&probe, &source, 0..probe.len(), flags == "i")
            .unwrap_or_else(|error| panic!("{pattern}: {error}"));
        let mut actual_count = 0;
        let mut actual_hash = 0x811c9dc5u32;
        for hit in cursor {
            actual_count += 1;
            for pos in [hit.range.start, hit.range.end] {
                actual_hash = (actual_hash ^ u32::try_from(pos).unwrap()).wrapping_mul(0x1000193);
            }
        }
        assert_eq!(actual_count, position(count), "{flags}: {pattern}");
        assert_eq!(
            actual_hash,
            u32::from_str_radix(hash, 16).unwrap(),
            "{flags}: {pattern}"
        );
    }
    for row in rows("invalid") {
        let source: Vec<_> = row[0].encode_utf16().collect();
        assert!(RegExpCursor::new(&probe, &source).is_err(), "{}", row[0]);
    }
}

#[test]
fn category_repeats_keep_exact_capture_units_and_window_ranges() {
    for row in rows("cursor") {
        let [name, wire, pattern, flags, from, to, hits] = row[..] else {
            panic!("invalid cursor row: {row:?}");
        };
        let doc = document(wire);
        let source: Vec<_> = pattern.encode_utf16().collect();
        let actual: Vec<_> =
            RegExpCursor::in_range(&doc, &source, position(from)..position(to), flags == "i")
                .unwrap_or_else(|error| panic!("{name}: {error}"))
                .collect();
        let expected: Vec<_> = hits
            .split_terminator(';')
            .map(|wire| {
                let mut parts = wire.split(':');
                let range = position(parts.next().unwrap())..position(parts.next().unwrap());
                let captures = parts
                    .map(|part| (part != "-").then(|| units(part)))
                    .collect();
                RegExpMatch { range, captures }
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
}

#[test]
fn category_repeats_support_pinned_replace_all_changes() {
    for row in rows("replace") {
        let [name, wire, pattern, flags, substitute, changes, result] = row[..] else {
            panic!("invalid replace row: {row:?}");
        };
        let doc = document(wire);
        let state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            StateConfig::new(&[], true),
        )
        .unwrap();
        let source: Vec<_> = pattern.encode_utf16().collect();
        let substitute: Vec<_> = substitute.encode_utf16().collect();
        let query = SearchQuery::from_input(
            &source,
            SearchOptions {
                regexp: true,
                case_sensitive: flags == "u",
                ..SearchOptions::default()
            },
        )
        .with_replacement(&substitute);
        assert!(query.is_valid(), "{name}: unsupported query");
        let plan = query
            .plan(&state, QueryCommand::ReplaceAll)
            .unwrap()
            .unwrap();
        let actual: Vec<_> = plan
            .transaction
            .changes
            .iter_changes(false)
            .map(|(range, _, inserted)| (range, inserted.to_lines()))
            .collect();
        let expected: Vec<_> = changes
            .split(';')
            .map(|change| {
                let mut fields = change.split(':');
                let range = position(fields.next().unwrap())..position(fields.next().unwrap());
                (range, lines(fields.next().unwrap()))
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
        let tx = plan.transaction.apply(&state).unwrap();
        assert_eq!(tx.state.text().to_lines(), lines(result), "{name}");
        assert_eq!(tx.inverse.apply(tx.state.text()).unwrap(), doc, "{name}");
    }
}
