use codemirror_legacy_modes::legacy_modes::{LegacySqlPattern, sql};
use codemirror_stream_parser::{
    StreamParser, read_token,
    utf16::{RegExp, scanner_line::ScannerLine},
};
use serde_json::{Value, json};
use std::{
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

#[test]
fn original_units_and_shared_regexp_state_match_the_pinned_scanner() {
    for line in include_str!("fixtures/sql_character_patterns.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let patterns: Vec<(String, String)> =
            serde_json::from_value(row["patterns"].clone()).unwrap();
        let patterns: Vec<LegacySqlPattern> = patterns
            .iter()
            .map(|(s, flags)| Arc::new(Mutex::new(RegExp::new(s, flags).unwrap())))
            .collect();
        let keys: [usize; 3] = serde_json::from_value(row["keys"].clone()).unwrap();
        let [operator, brackets, punctuation] = keys.map(|i| Some(patterns[i].clone()));
        let mode = sql(Default::default()).with_patterns(operator, brackets, punctuation);
        let mut state = mode.start_state(2);
        let line = ScannerLine::new(serde_json::from_value(row["units"].clone()).unwrap());
        let mut stream = line.stream(NonZeroUsize::new(4).unwrap(), 2);
        let mut tokens = vec![];
        while !stream.eol() {
            let t = read_token(&mode, &mut state, 0, &mut stream).unwrap();
            tokens.push(json!([
                line.unit(t.range.start),
                line.unit(t.range.end),
                t.style,
                patterns
                    .iter()
                    .map(|re| re.lock().unwrap().last_index)
                    .collect::<Vec<_>>()
            ]));
        }
        assert_eq!(json!(tokens), row["tokens"], "{}", row["name"]);
    }
}
