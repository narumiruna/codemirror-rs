use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, Text},
};
use codemirror_view::view::utf16::{
    decorations::{Decoration, DecorationSet, ReplaceSpec, WidgetSpec},
    display::{DisplayBlockKind, DisplayRun, plan_display},
};

#[test]
fn mapped_widgets_keep_their_instances_at_the_new_unit_positions() {
    #[derive(Debug, PartialEq)]
    struct HostWidget(u8); // Does not need to implement Clone.

    let text = Text::from_lines(&[&[0xd83d, 0xde00], &[0xdc00]]).unwrap();
    let inline = Decoration::replace(Some(HostWidget(1)), ReplaceSpec::default());
    let block = Decoration::widget(
        HostWidget(2),
        WidgetSpec {
            block: true,
            ..Default::default()
        },
    );
    let set = DecorationSet::new(
        &text,
        vec![
            inline.try_range(1..3).unwrap(),
            block.try_range(4..4).unwrap(),
        ],
        false,
    )
    .unwrap();
    let changes = ChangeSet::of(
        text.len(),
        [Change::new(0..0, Text::from_lines(&[&[0xd800]]).unwrap())],
    )
    .unwrap();
    let mapped = set.map(&changes).unwrap();
    assert_eq!(
        plan_display(&text, std::slice::from_ref(&mapped)).unwrap_err(),
        EditError::InvalidRange
    );

    let blocks = plan_display(&changes.apply(&text).unwrap(), &[mapped]).unwrap();
    assert_eq!(blocks.len(), 3);
    let DisplayBlockKind::Line(runs) = &blocks[0].kind else {
        panic!("expected a joined line");
    };
    let [
        DisplayRun::Text(head),
        DisplayRun::Widget { range, decoration },
        DisplayRun::Text(tail),
    ] = runs.as_slice()
    else {
        panic!("expected text around the inline replacement");
    };
    assert_eq!(
        (head.clone(), range.clone(), tail.clone()),
        (0..2, 2..4, 4..5)
    );
    assert!(decoration.same_instance(&inline));
    let DisplayBlockKind::Widget(decoration) = &blocks[1].kind else {
        panic!("expected a block widget at EOF");
    };
    assert_eq!(blocks[1].range, 5..5);
    assert!(decoration.same_instance(&block));
    assert!(matches!(&blocks[2].kind, DisplayBlockKind::Line(runs) if runs.is_empty()));
    assert_eq!(blocks[2].range, 5..5);
}
