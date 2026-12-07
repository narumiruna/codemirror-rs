use std::{num::NonZeroUsize, ptr};

use codemirror_stream_parser::utf16::{StreamMatch, StringStream};
use serde_json::{Value, json};

struct Hit {
    index: Option<usize>,
    captures: [Vec<u16>; 2],
}

impl StreamMatch for &Hit {
    fn index(&self) -> Option<usize> {
        self.index
    }
    fn first_len(&self) -> usize {
        self.captures[0].len()
    }
}

#[test]
fn caller_patterns_observe_current_fields_and_keep_original_matches() {
    let rows: Vec<Value> = serde_json::from_str(include_str!("fixtures/delegated.json")).unwrap();
    for row in rows {
        let op = row[0].as_str().unwrap();
        let mut stream = StringStream::new(&[97, 0xd800, 98], NonZeroUsize::new(4).unwrap(), 2);
        let mut calls = Vec::new();
        let result = match op {
            "predicate" | "tester" | "repeat-throw" => {
                let test = |s: &mut StringStream<'_>, ch| {
                    calls.push(vec![ch]);
                    if op == "repeat-throw" && calls.len() > 1 {
                        return Err("error");
                    }
                    s.pos = 1;
                    Ok(true)
                };
                if op == "repeat-throw" {
                    stream.try_eat_while_with(test).map(|v| json!(v))
                } else {
                    stream.try_eat_with(test).map(|v| json!(v))
                }
            }
            _ => {
                stream.pos = 1;
                let hit = Hit {
                    index: (op != "global").then_some(usize::from(op == "late")),
                    captures: [vec![0xd83d, 0xdc08], vec![0xd800]],
                };
                stream
                    .try_match_with(op != "peek", |s, suffix| {
                        calls.push(suffix.to_vec());
                        s.string = &[90];
                        s.pos = 5;
                        if op == "throw" {
                            Err("error")
                        } else {
                            Ok(Some(&hit))
                        }
                    })
                    .map(|opt| {
                        json!(opt.map(|found| {
                            assert!(ptr::eq(found, &hit));
                            &found.captures
                        }))
                    })
            }
        };
        assert_eq!(
            json!([
                op,
                calls,
                stream.pos,
                stream.string,
                result.unwrap_or_else(|err| json!(err))
            ]),
            row
        );
    }
}
