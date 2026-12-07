use codemirror_languages::language::css::{
    CssDocument, CssTop, CssUnitClockScheduler, CssUnitIdleClock, css_language, css_syntax_utf16,
    parse_raw_utf16,
};
use codemirror_state::{
    Text,
    utf16::{EditorSelection, EditorState, TextInput},
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};

#[derive(Default)]
struct Signature {
    hash: u32,
    nodes: usize,
    errors: usize,
}
impl Signature {
    fn new() -> Self {
        Self {
            hash: 2166136261,
            ..Default::default()
        }
    }
    fn node(&mut self, depth: usize, name: &str, from: usize, to: usize) {
        for v in std::iter::once(depth)
            .chain(name.bytes().map(usize::from))
            .chain([0, from, to])
        {
            self.hash = (self.hash ^ v as u32).wrapping_mul(16777619);
        }
        self.nodes += 1;
        self.errors += usize::from(name == "⚠");
    }
    fn check(self, row: &Value) {
        assert_eq!(
            json!([self.nodes, self.errors, self.hash]),
            json!([row["nodes"], row["errors"], row["hash"]]),
            "{row}"
        );
    }
}
#[test]
fn repeated_recovery_forks_do_not_copy_the_whole_css_stack() {
    for line in include_str!("fixtures/css_repeated_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc = format!(
            "[\n{}0]",
            "{\"a\":1},\n".repeat(row["count"].as_u64().unwrap() as usize)
        );
        let units: Vec<_> = doc.encode_utf16().collect();
        let check = |tree: &codemirror_languages::language::lezer::SyntaxTree| {
            let mut signature = Signature::new();
            let mut stack = vec![(0, tree.root())];
            while let Some((depth, n)) = stack.pop() {
                let r = n.range();
                signature.node(depth, n.name(), r.start, r.end);
                stack.extend(n.children().rev().map(|c| (depth + 1, c)));
            }
            signature.check(&row);
        };
        check(&parse_raw_utf16(CssTop::Sheet, &units, false).unwrap());
        let byte = CssDocument::parse(Text::new(&doc));
        let mut signature = Signature::new();
        for n in byte.nodes() {
            let r = n.range();
            signature.node(
                std::iter::successors(n.parent(), |p| p.parent()).count(),
                n.kind().name(),
                r.start,
                r.end,
            );
        }
        signature.check(&row);
        let mut view = EditorView::new(
            EditorState::new_with_extensions(
                TextInput::Units(&units),
                EditorSelection::single(0, 0),
                css_language().timed_viewport_extension_utf16(|| 0),
            )
            .unwrap(),
        );
        let worker = CssUnitClockScheduler::view_worker();
        for _ in 0..4 {
            let Some(ticket) = worker.pending(&view).unwrap() else {
                break;
            };
            worker
                .run(
                    &mut view,
                    &ticket,
                    usize::MAX,
                    CssUnitIdleClock {
                        now_ms: &mut || 0,
                        time_remaining_ms: None,
                        input_pending: None,
                    },
                )
                .unwrap();
        }
        let syntax = css_syntax_utf16(view.state()).unwrap().unwrap();
        assert!(syntax.complete());
        check(syntax.tree());
    }
}
