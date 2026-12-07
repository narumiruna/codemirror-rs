use std::ops::Range;

use codemirror_state::{ChangeSpec, EditorState, Text, utf16};
use serde_json::{Value, json};

trait Document: Clone {
    fn from_rows(lines: &[String]) -> Self;
    fn slice(&self, r: Range<usize>) -> Self;
    fn append(&self, other: &Self) -> Self;
    fn apply(&self, changes: Vec<(Range<usize>, Self)>) -> Self;
    fn children(&self) -> Option<&[Self]>;
    fn same(&self, other: &Self) -> bool;
    fn units(&self) -> Vec<Vec<u16>>;
    fn len(&self) -> usize;
}

impl Document for Text {
    fn from_rows(lines: &[String]) -> Self {
        Text::from_lines(&lines.iter().map(String::as_str).collect::<Vec<_>>())
    }
    fn slice(&self, r: Range<usize>) -> Self {
        self.slice_owned(r).unwrap()
    }
    fn append(&self, other: &Self) -> Self {
        self.append_text(other).unwrap()
    }
    fn apply(&self, changes: Vec<(Range<usize>, Self)>) -> Self {
        let mut doc = self.clone();
        let specs = changes
            .iter()
            .map(|(r, d)| ChangeSpec::Text(r.clone(), d))
            .collect::<Vec<_>>();
        EditorState::from_text(self.clone())
            .changes_from_specs(&specs)
            .unwrap()
            .apply_to(&mut doc)
            .unwrap();
        doc
    }
    fn children(&self) -> Option<&[Self]> {
        self.children()
    }
    fn same(&self, other: &Self) -> bool {
        self.same_node(other)
    }
    fn len(&self) -> usize {
        self.len()
    }
    fn units(&self) -> Vec<Vec<u16>> {
        self.iter_lines()
            .map(|s| s.encode_utf16().collect())
            .collect()
    }
}

impl Document for utf16::Text {
    fn from_rows(lines: &[String]) -> Self {
        let lines: Vec<Vec<_>> = lines.iter().map(|s| s.encode_utf16().collect()).collect();
        utf16::Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
    }
    fn slice(&self, r: Range<usize>) -> Self {
        self.slice(r).unwrap()
    }
    fn append(&self, other: &Self) -> Self {
        self.append(other).unwrap()
    }
    fn apply(&self, changes: Vec<(Range<usize>, Self)>) -> Self {
        utf16::ChangeSet::of(
            self.len(),
            changes.into_iter().map(|(r, d)| utf16::Change::new(r, d)),
        )
        .unwrap()
        .apply(self)
        .unwrap()
    }
    fn children(&self) -> Option<&[Self]> {
        self.children()
    }
    fn same(&self, other: &Self) -> bool {
        self.same_node(other)
    }
    fn len(&self) -> usize {
        self.len()
    }
    fn units(&self) -> Vec<Vec<u16>> {
        self.to_lines()
    }
}

fn visit<D: Document>(doc: &D, seen: &mut Vec<D>, nodes: &mut Vec<Value>) -> usize {
    if let Some(id) = seen.iter().position(|n| n.same(doc)) {
        return id;
    }
    let id = seen.len();
    seen.push(doc.clone());
    let lines = doc.units();
    let len = lines.iter().map(Vec::len).sum::<usize>() + lines.len() - 1;
    let hash = lines
        .iter()
        .flat_map(|line| line.iter().copied().map(u32::from).chain([65536]))
        .fold(2166136261, |n, unit| (n ^ unit).wrapping_mul(16777619));
    let children = doc
        .children()
        .map(|c| c.iter().map(|n| visit(n, seen, nodes)).collect::<Vec<_>>());
    nodes.push(json!([id, len, lines.len(), hash, children]));
    id
}

fn replay<D: Document>() {
    let mut docs: Vec<D> = Vec::new();
    let mut seen = Vec::new();
    for row in include_str!("fixtures/text_children.jsonl").lines() {
        let expected: Value = serde_json::from_str(row).unwrap();
        let op = &expected["op"];
        let n = |v: &Value| v.as_u64().unwrap() as usize;
        let source = n(&op[1]);
        let doc = match op[0].as_str().unwrap() {
            "lines" => D::from_rows(
                &(0..source)
                    .map(|i| {
                        if i % 11 == 0 {
                            String::new()
                        } else if i % 7 == 0 {
                            "x\n\r".into()
                        } else {
                            i.to_string()
                        }
                    })
                    .collect::<Vec<_>>(),
            ),
            "slice" => docs[source].slice(n(&op[2])..n(&op[3])),
            "append" => docs[source].append(&docs[n(&op[2])]),
            "edits" => docs[source].apply(
                op[2]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| (n(&s[0])..n(&s[1]), docs[n(&s[2])].clone()))
                    .collect(),
            ),
            _ => unreachable!(),
        };
        let mut nodes = Vec::new();
        assert_eq!(
            visit(&doc, &mut seen, &mut nodes),
            n(&expected["id"]),
            "{op}"
        );
        assert_eq!(json!(nodes), expected["nodes"], "{op}");
        docs.push(doc);
    }
}

#[test]
fn native_child_layout_content_and_identity() {
    replay::<Text>()
}

#[test]
fn unit_child_layout_content_and_identity() {
    replay::<utf16::Text>()
}

fn check_sparse_edit<D: Document>() {
    let mut doc = D::from_rows(&["x".into(), String::new()]);
    for _ in 0..27 {
        doc = doc.append(&doc);
    }
    let middle = doc.len() / 2;
    let changed = doc.apply(vec![(middle..middle + 1, D::from_rows(&["y".into()]))]);
    assert_eq!(changed.len(), doc.len());
    assert!(doc.children().unwrap()[0].same(&changed.children().unwrap()[0]));
    assert_eq!(
        changed.slice(middle - 2..middle + 3).units(),
        [[120], [121], [120]]
    );
    assert_eq!(doc.slice(middle..middle + 1).units(), [[120]]);
}

#[test]
fn sparse_access_to_shared_documents() {
    check_sparse_edit::<Text>();
    check_sparse_edit::<utf16::Text>();
}

#[test]
fn native_children_exclude_complete_raw_crlf() {
    let doc = Text::new("x\r\n".repeat(32));
    let children = doc.children().unwrap();
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].line_count(), 32);
    assert_eq!(children[0].line(32).unwrap().text, "x");
    assert!(children[1].is_empty());
    assert_eq!(children[0].len() + 2, doc.len());
    let whole = doc.slice_owned(0..doc.len() - 2).unwrap();
    assert!(whole.same_node(&children[0]));
    let partial = doc.slice_owned(0..doc.len() - 1).unwrap();
    assert!(!partial.same_node(&children[0]));
    assert_eq!(partial.line(32).unwrap().text, "x\r");
}
