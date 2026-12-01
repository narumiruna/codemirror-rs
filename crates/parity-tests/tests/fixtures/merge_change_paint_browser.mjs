// Capture with capture_browser_fixture.mjs, package @codemirror/merge.
import {MergeView, unifiedMergeView} from '@codemirror/merge';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
function bytes(raw, pos) {
    let units = 0, count = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        if (units === pos) return count;
        units += scalar === '\r\n' ? 1 : scalar.length;
        count += encoder.encode(scalar).length;
    }
    if (pos >= units) return count; // Clamp the virtual EOF sentinel.
    throw Error(`Non-scalar boundary at ${pos}`);
}

function collect(view, raw, side) {
    const plan = {side, blocks: [], lines: [], text: []};
    for (const source of view.state.facet(EditorView.decorations)) {
        const set = typeof source === 'function' ? source(view) : source;
        set.between(0, view.state.doc.length, (from, to, value) => {
            const spec = value.spec;
            if (spec.class === 'cm-changedLine') plan.lines.push(bytes(raw, from));
            if (spec.class === 'cm-changedText') plan.text.push([bytes(raw, from), bytes(raw, to)]);
            if (spec.class === (side === 'a' ? 'cm-deletedLine' : 'cm-insertedLine')) {
                if (spec.tagName !== (side === 'a' ? 'del' : 'ins')) throw Error('incorrect changed tag');
                plan.blocks.push([bytes(raw, from), bytes(raw, to)]);
            }
        });
    }
    return plan;
}

const cases = [
    ['separate changes and an EOF chunk', 'same\nold 🍎\nseparate long bridge\nold tail', 'same\nnew 🍋\nseparate long bridge\nnew tail'],
    ['empty line within a change', 'prefix\nold 🍎\n\nold 🍋\nshared end', 'prefix\nnew 🦀\n\nnew 🌱\nshared end'],
    ['several changed spans on one line', 'cat a unchanged words dog b here', 'fox a unchanged words pig b here'],
    ['CRLF', 'same\r\nold 🍎\r\nkept text\r\nold tail', 'same\r\nnew 🍋\r\nkept text\r\nnew tail'],
    ['delete all text', 'start 🍎\nalso old', ''],
    ['no changes', 'keep', 'keep'],
    ['changed terminal line LF', 'start\nold 🍎', 'start\nnew 🍋\n'],
    ['changed terminal line CRLF on A', 'start\r\nold 🍎\r\n', 'start\r\nnew 🍋'],
    ['unchanged terminal line CRLF', 'start\r\nold 🍎\r\n', 'start\r\nnew 🍋\r\n'],
];

globalThis.nativeSupport = cases.flatMap(([name, a, b]) => [true, false].map(highlightChanges => {
    const pair = new MergeView({a: {doc: a}, b: {doc: b}, highlightChanges, parent: document.body});
    const unified = new EditorView({doc: b, parent: document.body, extensions: unifiedMergeView({original: a, highlightChanges})});
    try {
        const viewport = (view, raw) => [bytes(raw, view.viewport.from), bytes(raw, view.viewport.to)];
        return JSON.stringify({name, a, b, highlightChanges,
            viewports: [viewport(pair.a, a), viewport(pair.b, b), viewport(unified, b)],
            plans: [collect(pair.a, a, 'a'), collect(pair.b, b, 'b'), collect(unified, b, 'b')]});
    } finally {
        unified.destroy();
        pair.destroy();
    }
}));
