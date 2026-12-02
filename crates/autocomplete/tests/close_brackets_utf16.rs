//! Replay the pinned headless close-bracket commands and input handler.

use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_autocomplete::brackets::utf16::{
    CloseBracketData, CloseBracketSyntax, close_bracket_data, close_bracket_syntax_provider,
    close_brackets, close_brackets_enabled, delete_bracket_pair, handle_input, insert_bracket,
};
use codemirror_state::{
    Assoc, Precedence, Transaction as ByteTransaction,
    utf16::{
        ChangePermission, ChangeSet, Compartment, EditorSelection, EditorState, Extension,
        SelectionRange, StateConfig, Text, TextInput, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};

#[test]
fn replay_pinned_close_brackets() {
    let mut replay = None;
    let mut name = "";
    for row in include_str!("fixtures/close_brackets_utf16.tsv").lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [
            case,
            option,
            doc,
            initial,
            action,
            nodes,
            meta,
            lines,
            expected_selection,
            installed,
        ] = fields[..]
        else {
            panic!("invalid fixture row: {row}");
        };
        if case != name {
            name = case;
            replay = Some(Replay::new(option, &decode_text(doc), selection(initial)));
        }
        let replay = replay.as_mut().unwrap();
        if !nodes.is_empty() {
            *replay.syntax.lock().unwrap() = Some(Syntax::new(nodes));
        }
        let actual = replay.step(action);
        assert_eq!(actual.as_deref().unwrap_or("-"), meta, "{name}: {action}");
        assert_eq!(replay.state.text(), &decode_text(lines), "{name}: {action}");
        assert_eq!(
            replay.state.selection(),
            &selection(expected_selection),
            "{name}: {action}"
        );
        assert_eq!(
            close_brackets_enabled(&replay.state).unwrap(),
            installed == "1",
            "{name}: {action}"
        );
    }
}

#[test]
fn read_only_input_and_backspace_do_not_consult_language_data() {
    let extensions = Extension::group([
        StateConfig::default().with_read_only(true).into(),
        close_brackets(),
        close_bracket_data(|_, _| panic!("read-only commands must not read data")),
    ]);
    let state = EditorState::new_with_extensions(
        TextInput::Units(&utf16("()")),
        EditorSelection::single(1, 1),
        extensions,
    )
    .unwrap();
    assert!(
        handle_input(&state, 1..1, &utf16("("), false)
            .unwrap()
            .is_none()
    );
    assert!(delete_bracket_pair(&state).unwrap().is_none());
}

struct Replay {
    state: EditorState,
    tracker: Compartment,
    saved: Option<EditorState>,
    syntax: Arc<Mutex<Option<Syntax>>>,
}

impl Replay {
    fn new(option: &str, doc: &Text, selection: EditorSelection) -> Self {
        let tracker = Compartment::new();
        let syntax = Arc::new(Mutex::new(None));
        let separator = match option {
            "prefix_separator" => utf16("|"),
            "expanded_separator" | "separator" => utf16("||"),
            _ => Vec::new(),
        };
        let mut settings = StateConfig::new(&separator, true).with_read_only(option == "readonly");
        if option == "words" {
            settings = settings
                .with_word_characters(|_, pos| (pos > 2).then(|| Arc::from([0xd800, 0x21])));
        } else if option == "filtered" {
            settings = settings.with_change_filter(|_, _| ChangePermission::Reject);
        }
        let mut extensions = vec![
            settings.into(),
            tracker.of(if option == "detached" {
                Extension::default()
            } else {
                close_brackets()
            }),
        ];
        let data = match option {
            "lone" => Some(brackets(vec![vec![0xd800]])),
            "astral" => Some(CloseBracketData {
                before: Some(vec![0xdfff]),
                ..brackets(vec![utf16("🙈")])
            }),
            "width" => Some(brackets(vec![vec![0xffff]])),
            "last" => Some(brackets(vec![utf16("\u{10ffff}")])),
            "before_low" => Some(CloseBracketData {
                before: Some(vec![0xde00]),
                ..Default::default()
            }),
            "empty_before" => Some(CloseBracketData {
                before: Some(Vec::new()),
                ..Default::default()
            }),
            "empty_list" | "position" => Some(brackets(vec![])),
            "multi" => Some(brackets(["@", "@@", "@@@"].map(utf16).to_vec())),
            "newline" => Some(brackets(vec![utf16("\n")])),
            "prefix" => Some(prefixes(vec![vec![0xd800, 0x72]])),
            "prefix_separator" => Some(prefixes(vec![utf16("|r")])),
            "expanded_separator" => Some(prefixes(vec![utf16("||r")])),
            "python" => {
                let tree = syntax.clone();
                extensions.push(close_bracket_syntax_provider(move |_, visit| {
                    if let Some(tree) = tree.lock().unwrap().as_ref() {
                        visit(tree);
                    }
                }));
                Some(CloseBracketData {
                    string_prefixes: [
                        "f", "fr", "rf", "r", "u", "b", "br", "rb", "F", "FR", "RF", "R", "U", "B",
                        "BR", "RB",
                    ]
                    .map(utf16)
                    .to_vec(),
                    ..brackets(
                        ["(", "[", "{", "'", "\"", "'''", "\"\"\""]
                            .map(utf16)
                            .to_vec(),
                    )
                })
            }
            _ => None,
        };
        if let Some(data) = data {
            let data = Arc::new(data);
            extensions.push(close_bracket_data(move |_, _| Some(data.clone())));
        }
        if option == "position" {
            let data = Arc::new(CloseBracketData {
                before: Some(utf16(",")),
                ..brackets(vec![utf16("<")])
            });
            extensions.push(
                close_bracket_data(move |_, head| (head > 0).then(|| data.clone()))
                    .with_precedence(Precedence::High),
            );
        }
        let state = EditorState::new_with_extensions(
            TextInput::Text(doc),
            selection,
            Extension::group(extensions),
        )
        .unwrap();
        Self {
            state,
            tracker,
            saved: None,
            syntax,
        }
    }

    fn step(&mut self, action: &str) -> Option<String> {
        let parts: Vec<_> = action.split(':').collect();
        let state = &self.state;
        let plan = match parts[..] {
            ["insert", units] => insert_bracket(state, &decode_units(units)).unwrap(),
            ["backspace"] => delete_bracket_pair(state).unwrap(),
            ["type", start, end, composing, units] => handle_input(
                state,
                number(start)..number(end),
                &decode_units(units),
                composing == "1",
            )
            .unwrap(),
            ["move", main, ranges] => Some(
                state
                    .resolve_transaction(&[TransactionSpec {
                        selection: Some(&selection(&format!("{main}:{ranges}"))),
                        ..Default::default()
                    }])
                    .unwrap(),
            ),
            ["edit", start, end, text] => {
                let changes = ChangeSet::of(
                    state.text().len(),
                    [codemirror_state::utf16::Change::new(
                        number(start)..number(end),
                        decode_text(text),
                    )],
                )
                .unwrap();
                Some(
                    state
                        .resolve_transaction(&[TransactionSpec {
                            changes: Some(TransactionChanges::Prepared(&changes)),
                            unfiltered: true,
                            ..Default::default()
                        }])
                        .unwrap(),
                )
            }
            ["install" | "remove"] => {
                let effect = self.tracker.reconfigure(if action == "install" {
                    close_brackets()
                } else {
                    Extension::default()
                });
                Some(
                    state
                        .resolve_transaction(&[TransactionSpec {
                            effects: &[effect],
                            ..Default::default()
                        }])
                        .unwrap(),
                )
            }
            ["save"] => {
                self.saved = Some(state.clone());
                None
            }
            ["restore"] => {
                self.state = self.saved.clone().unwrap();
                return None;
            }
            _ => panic!("invalid action: {action}"),
        };
        plan.map(|plan| {
            let meta = metadata(&plan);
            self.state = plan.apply(&self.state).unwrap().state;
            meta
        })
    }
}

fn metadata(plan: &TransactionPlan) -> String {
    let mut pos = 0;
    let changes = plan
        .changes
        .sections()
        .filter_map(|(old, insert)| {
            let from = pos;
            pos += old;
            insert.map(|insert| format!("{from}-{pos}={}", encode_text(insert)))
        })
        .collect::<Vec<_>>()
        .join(";");
    let event = plan
        .annotation(ByteTransaction::user_event_annotation())
        .map_or("", String::as_str);
    format!(
        "{event}/{}/{}/{changes}",
        u8::from(plan.scroll_into_view),
        plan.effects.len()
    )
}

fn number(s: &str) -> usize {
    s.parse().unwrap()
}
fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
fn brackets(units: Vec<Vec<u16>>) -> CloseBracketData {
    CloseBracketData {
        brackets: Some(units),
        ..Default::default()
    }
}
fn prefixes(units: Vec<Vec<u16>>) -> CloseBracketData {
    CloseBracketData {
        string_prefixes: units,
        ..Default::default()
    }
}

fn decode_units(s: &str) -> Vec<u16> {
    s.split(',')
        .filter(|field| !field.is_empty())
        .map(|field| u16::from_str_radix(field, 16).unwrap())
        .collect()
}

fn decode_text(s: &str) -> Text {
    let lines = s.split('|').map(decode_units).collect::<Vec<_>>();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn encode_text(text: &Text) -> String {
    text.to_lines()
        .iter()
        .map(|line| {
            line.iter()
                .map(|u| format!("{u:x}"))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn selection(s: &str) -> EditorSelection {
    let (main, ranges) = s.split_once(':').unwrap();
    let ranges = ranges
        .split(',')
        .map(|s| {
            let (anchor, head) = s.split_once('-').unwrap();
            SelectionRange::new(number(anchor), number(head))
        })
        .collect();
    EditorSelection::new(ranges, number(main)).unwrap()
}

// Supply the pinned Python tree captured before each step. The lossless
// close-bracket API consumes node geometry, not a native parser or node types.
struct Syntax(Vec<Node>);
struct Node {
    range: Range<usize>,
    parent: Option<usize>,
    children: Vec<usize>,
}

impl Syntax {
    fn new(encoded: &str) -> Self {
        let mut nodes: Vec<Node> = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        for node in encoded.split(';') {
            let parts: Vec<_> = node.split(':').map(number).collect();
            let [depth, from, to] = parts[..] else {
                panic!("invalid syntax node: {node}");
            };
            stack.truncate(depth);
            let parent = stack.last().copied();
            let id = nodes.len();
            if let Some(parent) = parent {
                nodes[parent].children.push(id);
            }
            nodes.push(Node {
                range: from..to,
                parent,
                children: Vec::new(),
            });
            stack.push(id);
        }
        Self(nodes)
    }
}

impl CloseBracketSyntax for Syntax {
    fn resolve(&self, pos: usize, side: Option<Assoc>) -> Option<usize> {
        let mut head = 0;
        while let Some(&child) = self.0[head].children.iter().find(|&&child| {
            let range = &self.0[child].range;
            !range.is_empty()
                && (range.start < pos || range.start == pos && side == Some(Assoc::After))
                && (pos < range.end || pos == range.end && side == Some(Assoc::Before))
        }) {
            head = child;
        }
        Some(head)
    }
    fn range(&self, node: usize) -> Range<usize> {
        self.0[node].range.clone()
    }
    fn parent(&self, node: usize) -> Option<usize> {
        self.0[node].parent
    }
    fn first_child(&self, node: usize) -> Option<usize> {
        self.0[node].children.first().copied()
    }
}
