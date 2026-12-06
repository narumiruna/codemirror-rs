use codemirror_rs::{language::json::json_parse_linter_utf16, utf16::Text};
use serde_json::{Value, json};

fn observe(input: &[u16]) -> serde_json::Value {
    let text = Text::from_lines(&[input]).unwrap();
    json!(
        json_parse_linter_utf16(&text)
            .unwrap()
            .map(|d| (d.position, d.message))
    )
}

fn fingerprint(cases: impl IntoIterator<Item = Vec<u16>>) -> (usize, String) {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut count = 0;
    for input in cases {
        let bytes = serde_json::to_vec(&json!([input, observe(&input)])).unwrap();
        for byte in bytes.into_iter().chain(*b"\n") {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
        count += 1;
    }
    (count, format!("{hash:016x}"))
}

#[test]
fn lossless_json_linter_matches_pinned_token_and_context_matrix() {
    let matrix: Value =
        serde_json::from_str(include_str!("fixtures/json_utf16_lint_matrix.jsonl")).unwrap();
    let groups =
        |name: &str| serde_json::from_value::<Vec<Vec<u16>>>(matrix[name].clone()).unwrap();
    let contexts: Vec<[Vec<u16>; 2]> = serde_json::from_value(matrix["contexts"].clone()).unwrap();
    let (tokens, prefixes, alphabet) = (groups("tokens"), groups("prefixes"), groups("alphabet"));
    let results: Vec<(usize, String)> = serde_json::from_value(matrix["results"].clone()).unwrap();
    assert_eq!(contexts.len() + prefixes.len(), results.len());
    let context_cases = contexts.iter().map(|[pre, post]| {
        fingerprint(tokens.iter().flat_map(|token| {
            [
                [pre.as_slice(), token, post].concat(),
                [pre.as_slice(), token].concat(),
                [pre.as_slice(), &[13, 10], token, post].concat(),
                [pre.as_slice(), &[13], token, &[10], post].concat(),
            ]
        }))
    });
    let prefix_cases = prefixes.iter().map(|pre| {
        fingerprint(alphabet.iter().flat_map(|a| {
            alphabet
                .iter()
                .map(move |b| [pre.as_slice(), a, b].concat())
        }))
    });
    for (index, (actual, expected)) in context_cases.chain(prefix_cases).zip(results).enumerate() {
        assert_eq!(actual, expected, "matrix group {index}");
    }
}
