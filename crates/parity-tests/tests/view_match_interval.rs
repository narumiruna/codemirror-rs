use std::{ops::Range, sync::mpsc};

use codemirror_rs::{
    EditorState, Text,
    view::{
        EditorView, MarkDecoration, MatchDecorator, ViewPlugin, ViewUpdate, Viewport,
        decorations::DecorationSet,
    },
};
use regex::Regex;
use serde_json::Value;

fn matches(set: &DecorationSet<()>) -> Vec<[usize; 2]> {
    set.iter(0).map(|range| [range.from, range.to]).collect()
}

fn byte_range(value: &Value) -> Range<usize> {
    let [from, to] = serde_json::from_value::<[usize; 2]>(value.clone()).unwrap();
    from..to
}

struct MatchProbe {
    matcher: MatchDecorator,
    decorations: DecorationSet<()>,
    reports: mpsc::Sender<(bool, Vec<[usize; 2]>)>,
}

impl ViewPlugin for MatchProbe {
    fn update(&mut self, update: &ViewUpdate<'_>) {
        self.decorations = self.matcher.update_deco(update, &self.decorations).unwrap();
        self.reports
            .send((update.viewport_moved(), matches(&self.decorations)))
            .unwrap();
    }
}

#[test]
fn match_decorations_follow_visible_ranges_not_the_enclosing_interval() {
    let mut rows = include_str!("fixtures/view_match_interval.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let seed = rows.next().unwrap();
    let mut view = EditorView::<()>::new(EditorState::new(seed["doc"].as_str().unwrap()));
    let viewport = |text: &Text, row: &Value| {
        let visible = row["visible"].as_array().unwrap().iter().map(byte_range);
        Viewport::new(text, byte_range(&row["viewport"]), visible).unwrap()
    };
    let expected =
        |row: &Value| serde_json::from_value::<Vec<[usize; 2]>>(row["matches"].clone()).unwrap();

    view.set_viewport_geometry(viewport(view.state().text(), &seed))
        .unwrap();
    let matcher = MatchDecorator::new(Regex::new("@[a-z]+").unwrap(), MarkDecoration::new("match"))
        .with_max_length(2);
    let decorations = matcher
        .create_state_deco(view.state(), view.viewport())
        .unwrap();
    assert_eq!(matches(&decorations), expected(&seed));
    let (sender, receiver) = mpsc::channel();
    view.add_plugin(MatchProbe {
        matcher,
        decorations,
        reports: sender,
    });

    for row in rows {
        view.set_viewport_geometry(viewport(view.state().text(), &row))
            .unwrap();
        assert_eq!(
            receiver.try_recv().unwrap(),
            (row["viewportMoved"].as_bool().unwrap(), expected(&row)),
            "{}",
            row["step"].as_str().unwrap()
        );
    }
}
