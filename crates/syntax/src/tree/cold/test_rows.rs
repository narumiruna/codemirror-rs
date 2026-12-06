use super::{Body, Builder, Parser, Record, SyntaxTree, Work};

pub(crate) fn probe(
    parser: &Parser,
    tape: &[Record],
    end: usize,
    work: &Work,
    mut emit: impl FnMut(&[usize]),
) -> (Option<SyntaxTree>, usize, usize) {
    let mut builder = Builder::new(parser, [&[], tape], end, work);
    let before = work.remaining();
    let root = builder.build(usize::from(parser.top_rule[1])).unwrap();
    let built = work.remaining();
    let tree = builder.publish(root, parser).unwrap();
    let published = work.remaining();

    // Receipt walk only. Production never serializes or hashes its rows.
    let mut pending = vec![(root, 0)];
    while let Some((id, depth)) = pending.pop() {
        let item = &builder.objects[id];
        let len = item.end - item.start;
        match &item.body {
            Body::Tree {
                term,
                children,
                ahead,
            } => {
                emit(&[
                    0,
                    depth,
                    item.start,
                    len,
                    *term,
                    children.len(),
                    ahead.saturating_sub(item.end),
                ]);
                pending.extend(children.iter().rev().map(|&id| (id, depth + 1)));
            }
            Body::Buffer(data) => {
                let mut row = vec![1, depth, item.start, len, data.len() * 4];
                row.extend(data.iter().flatten().map(|&word| usize::from(word)));
                emit(&row);
            }
        }
    }
    (tree, before - built, built - published)
}
