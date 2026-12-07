// Compare a native publication with Lezer syntax at the same UTF-16 cutoff.
// This does not compare elapsed time or equate rounds with a clock deadline.
export function stoppedTree(parser, source, cutoff) {
    const partial = parser.startParse(source);
    partial.stopAt(cutoff);
    for (;;) {
        const tree = partial.advance();
        if (tree) return tree;
    }
}
