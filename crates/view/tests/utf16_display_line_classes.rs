use codemirror_state::utf16::{Text, UnitRange};
use codemirror_view::view::utf16::{
    decorations::{Decoration, DecorationSet, LineDecoration, ReplaceSpec},
    display::{DisplayBlockKind, plan_display_with_line_classes},
};

fn decode_range(input: &str) -> UnitRange<Decoration> {
    let fields: Vec<_> = input.split(',').collect();
    let [kind, from, to, class] = fields[..] else {
        panic!("invalid fixture range: {input}");
    };
    let decoration = match kind {
        "line" => Decoration::line(LineDecoration::new(class)),
        "inline" => Decoration::replace(None, ReplaceSpec::default()),
        "block" | "exclusive-block" => Decoration::replace(
            None,
            ReplaceSpec {
                block: true,
                inclusive: Some(kind == "block"),
                ..Default::default()
            },
        ),
        _ => panic!("unknown range kind: {kind}"),
    };
    decoration
        .try_range(from.parse().unwrap()..to.parse().unwrap())
        .unwrap()
}

fn decode_units(input: &str) -> Vec<u16> {
    input
        .as_bytes()
        .chunks(4)
        .map(|hex| u16::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn display_line_classes_match_pinned_chromium() {
    let fixture = include_str!("fixtures/utf16_display_line_classes.tsv");
    assert_eq!(fixture.lines().count(), 4);
    for row in fixture.lines() {
        let fields: Vec<_> = row.split('\t').collect();
        let [name, lines, sets, expected @ ..] = fields.as_slice() else {
            panic!("invalid fixture row: {row}");
        };
        let lines: Vec<_> = lines.split('/').map(decode_units).collect();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let sets: Vec<_> = sets
            .split('|')
            .map(|set| {
                DecorationSet::new(&text, set.split(';').map(decode_range).collect(), true).unwrap()
            })
            .collect();
        let plan = plan_display_with_line_classes(&text, &sets).unwrap();
        let actual: Vec<_> = plan
            .blocks()
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let range = format!(
                    "{}..{}:{}",
                    block.range.start,
                    block.range.end,
                    u8::from(block.break_after)
                );
                let classes = plan.line_classes(index);
                match block.kind {
                    DisplayBlockKind::Line(_) => format!("L:{range}:{classes}"),
                    DisplayBlockKind::Widget(_) => {
                        assert!(classes.is_empty());
                        format!("W:{range}")
                    }
                }
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
    }
}
