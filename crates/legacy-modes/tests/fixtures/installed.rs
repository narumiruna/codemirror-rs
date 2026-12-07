//! Shared consumer for the extracted package and the X11 frame probe.
use codemirror_rs::{
    legacy_modes::{
        LegacyClikeConfig, LegacyClikePatterns, LegacyCssConfig, LegacyCssKeywordOverrides,
        LegacyPattern, LegacyPythonPatterns, LegacyUnitDocument, LegacyXmlConfig,
        asn1::{Asn1Config, asn1},
        clike, mk_css, mk_python, mk_xml,
        simple_mode::{SimpleRule, SimpleToken, simple_mode},
        sql,
    },
    stream_parser::{StreamParser, utf16::RegExp},
    utf16::{
        ChangeSpec, EditorSelection, EditorState, StateField, TextInput, TransactionChanges,
        TransactionSpec, view::EditorView,
    },
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub fn rows() -> impl Iterator<Item = Value> {
    include_str!("installed_lexer.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}
fn re(p: &str, flags: &str) -> Option<LegacyPattern> {
    Some(Arc::new(Mutex::new(RegExp::new(p, flags).unwrap())))
}
fn rule(p: &str, style: &str) -> SimpleRule {
    SimpleRule {
        token: SimpleToken::Style(style.into()),
        ..SimpleRule::new(p)
    }
}

pub struct Installed {
    pub view: EditorView,
    read: Box<dyn Fn(&EditorState) -> Value>,
    original: EditorState,
    row: Value,
}
impl Installed {
    pub fn new(row: Value) -> Self {
        let settings = Default::default();
        match row["name"].as_str().unwrap() {
            "python" => Self::install(
                row,
                mk_python(Default::default())
                    .with_patterns(LegacyPythonPatterns {
                        operators: re(r"^\p{Surrogate}", "u"),
                        identifiers: re("^[a-z]+|^.", "iu"),
                        ..Default::default()
                    })
                    .syntax_field_utf16(settings),
            ),
            "sticky" | "sticky-chunk" => Self::install(
                row,
                mk_python(Default::default())
                    .with_patterns(LegacyPythonPatterns {
                        operators: re("^x", "y"),
                        ..Default::default()
                    })
                    .syntax_field_utf16(settings),
            ),
            "clike" => Self::install(
                row,
                clike(LegacyClikeConfig {
                    patterns: Some(Arc::new(LegacyClikePatterns {
                        number_start: re(r"^\uD800$", ""),
                        number: re(r"^\p{Surrogate}", "u"),
                        is_identifier_char: re("^[a-z]$", "i"),
                        is_punctuation_char: re(r"^\uDC00$", ""),
                        ..Default::default()
                    })),
                    ..Default::default()
                })
                .syntax_field_utf16(settings),
            ),
            "asn1" => Self::install(
                row,
                asn1(Asn1Config {
                    keywords: Some(["Z".into()].into()),
                    ..Default::default()
                })
                .syntax_field_utf16(settings),
            ),
            "css" => Self::install(
                row,
                mk_css(LegacyCssConfig {
                    inline: true,
                    keywords: LegacyCssKeywordOverrides {
                        property_keywords: Some(["x".into()].into()),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .syntax_field_utf16(settings),
            ),
            "xml" => Self::install(
                row,
                mk_xml(LegacyXmlConfig {
                    auto_self_closers: Some(["x𐀀y".into()].into()),
                    ..Default::default()
                })
                .syntax_field_utf16(settings),
            ),
            "sql" => Self::install(
                row,
                sql(Default::default())
                    .with_patterns(re(r"^\p{Surrogate}$", "u"), None, None)
                    .syntax_field_utf16(settings),
            ),
            name => {
                let (start, inside) = if name == "simple" {
                    (
                        vec![
                            SimpleRule {
                                unicode: true,
                                push: Some("inside".into()),
                                indent: true,
                                ..rule(r"\p{Surrogate}", "atom")
                            },
                            SimpleRule {
                                unicode: true,
                                ..rule(".", "string")
                            },
                        ],
                        vec![
                            SimpleRule {
                                pop: true,
                                dedent: true,
                                ..rule("Z", "number")
                            },
                            rule(".", "keyword"),
                        ],
                    )
                } else {
                    assert_eq!(name, "skip");
                    (
                        vec![
                            rule("a+", "string"),
                            SimpleRule {
                                push: Some("inside".into()),
                                ..rule("X", "atom")
                            },
                            rule(".", "number"),
                        ],
                        vec![
                            SimpleRule {
                                pop: true,
                                ..rule("Y", "keyword")
                            },
                            rule(".", "comment"),
                        ],
                    )
                };
                Self::install(
                    row,
                    simple_mode([("start", start), ("inside", inside)], Default::default())
                        .unwrap()
                        .syntax_field_utf16(settings),
                )
            }
        }
    }
    fn install<M: StreamParser + Send + Sync + 'static>(
        row: Value,
        field: StateField<LegacyUnitDocument<M>>,
    ) -> Self
    where
        M::State: Send + Sync,
    {
        let mut units = Vec::new();
        if let Some(prefix) = row["prefix"].as_array() {
            units.resize(
                prefix[1].as_u64().unwrap() as usize,
                prefix[0].as_u64().unwrap() as u16,
            );
        }
        units.extend(serde_json::from_value::<Vec<u16>>(row["units"].clone()).unwrap());
        let original = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            (&field).into(),
        )
        .unwrap();
        let read = Box::new(move |state: &EditorState| {
            let syntax = state.field(&field).unwrap().unwrap();
            assert_eq!(syntax.text().to_units(), state.text().to_units());
            json!(
                syntax
                    .tokens(0..syntax.text().len())
                    .unwrap()
                    .map(|s| json!([
                        s.range.start,
                        s.range.end,
                        s.tags.iter().map(|t| t.name()).collect::<Vec<_>>()
                    ]))
                    .collect::<Vec<_>>()
            )
        });
        Self {
            view: EditorView::new(original.clone()),
            original,
            read,
            row,
        }
    }
    pub fn spans(&self) -> Value {
        (self.read)(self.view.state())
    }
    pub fn check(&self, stage: usize) {
        assert_eq!(
            self.spans(),
            self.row["states"][stage],
            "{} {stage}",
            self.row["name"]
        );
        assert_eq!((self.read)(&self.original), self.row["states"][0]);
    }
    pub fn edit(&mut self, repair: bool) {
        let at = self.row["at"].as_u64().unwrap() as usize;
        let (remove, insert) = if repair {
            ("inserted", "removed")
        } else {
            ("removed", "inserted")
        };
        let range = at..at + self.row[remove].as_array().unwrap().len();
        let units: Vec<u16> = serde_json::from_value(self.row[insert].clone()).unwrap();
        self.view
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                    range,
                    insert: TextInput::Units(&units),
                }])),
                ..Default::default()
            }])
            .unwrap();
    }
}
