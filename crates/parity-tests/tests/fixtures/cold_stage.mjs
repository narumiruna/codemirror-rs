import assert from 'node:assert/strict';

function packed(tree) {
    let hash = 2166136261;
    tree.iterate({enter(n) { hash = Math.imul(hash ^ Number(n.tree == null), 16777619) >>> 0; }});
    return hash;
}

// All three fixtures stop inside the long string. Its closing quote is past
// the cutoff, so use the full token end for the projected byte coordinates.
export function coldStage(parser, source, rangedSource, ranges, layout, expectFork = false) {
    const cut = source.indexOf('"') + 10;
    const unit = tree => layout(tree, at => at, true);
    const byte = tree => layout(tree, at => Buffer.byteLength(source.slice(0, at)), true);
    const results = [false, true].map(strict => {
        const p = parser.configure({strict});
        const partial = p.startParse(source);
        partial.stopAt(cut);
        let tree, peak = 1;
        while (!(tree = partial.advance())) peak = Math.max(peak, partial.stacks.length);
        assert(!expectFork || peak > 1, 'expected multiple live LR stacks');
        const whole = p.parse(source), ranged = p.parse(rangedSource, [], ranges);
        return {whole: layout(whole), ranged: layout(ranged),
            staged: {cut, layout: unit(tree), byte: byte(tree),
                buffers: {whole: packed(whole), ranged: packed(ranged), stage: packed(tree)}}};
    });
    assert.deepEqual(results[0], results[1]);
    return results[0].staged;
}
