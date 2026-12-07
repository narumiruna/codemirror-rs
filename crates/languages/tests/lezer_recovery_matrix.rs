use codemirror_languages::{language::lezer::ParseError, language_data::lezer_language};
use codemirror_state::utf16::Text;

#[test]
fn edited_grammar_fragments_match_pinned_recovery_and_strict_errors() {
    let base = lezer_language();
    let strict = base.configure(Some(true), None);
    for row in include_str!("fixtures/lezer_recovery_matrix.jsonl").lines() {
        let (source, error, count, hash): (Vec<u16>, Option<usize>, usize, u32) =
            serde_json::from_str(row).unwrap();
        let text = Text::from_units(&source).unwrap();
        let syntax = base.parse_utf16(&text).unwrap();
        let mut pending = vec![syntax.root()];
        let (mut n, mut h) = (0, 2166136261u32);
        while let Some(node) = pending.pop() {
            for x in [
                u32::from(node.term()),
                node.range().start as u32,
                node.range().end as u32,
                u32::from(node.is_packed()),
            ] {
                h = (h ^ x).wrapping_mul(16777619);
            }
            n += 1;
            pending.extend(node.children().rev());
        }
        assert_eq!((n, h), (count, hash), "{source:?}");
        let offset = match strict.parse_utf16(&text) {
            Ok(_) => None,
            Err(ParseError::UnexpectedToken { offset, .. }) => Some(offset),
            Err(e) => panic!("{source:?}: {e}"),
        };
        assert_eq!(offset, error, "{source:?}");
    }
}
