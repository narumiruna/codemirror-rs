// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const zero = {margin: 0, minSize: 2};
const rows = [];
for (const [ending, separator] of [['LF', '\n'], ['CRLF', '\r\n']]) {
    for (const empty of [0, 1]) {
        const name = `${ending}: empty chunk on ${empty === 0 ? 'A' : 'B'}`;
        const docs = [0, 1].map(i => ['head😀', i === 0 ? 'old' : 'new words',
            'common 1', 'common 2', 'common 3', ...(i === empty ? [] : ['deleted 🍋']),
            'after 🦀', 'keep', 'last'].join(separator));
        const panes = docs.map(doc => ({doc, extensions: EditorState.lineSeparator.of(separator)}));
        const pair = new MergeView({a: panes[0], b: panes[1], parent: document.body});
        const views = [pair.a, pair.b];
        const chunks = pair.chunks;
        const starts = views.map(view => view.state.doc.toString().indexOf('after 🦀'));
        const byte = (view, pos) => encoder.encode(view.state.sliceDoc(0, pos)).length;
        const snapshot = () => views.map(view => {
            const ranges = [];
            for (const set of view.state.facet(EditorView.decorations)) {
                if (typeof set !== 'function') set.between(0, view.state.doc.length, (from, to, deco) => {
                    if (deco.spec.widget?.type === 'collapsed-unchanged-code') ranges.push([byte(view, from), byte(view, to)]);
                });
            }
            return ranges;
        });
        const expand = i => {
            const view = views[i];
            const widget = [...view.dom.querySelectorAll('.cm-collapsedLines')]
                .find(node => view.posAtDOM(node) === starts[i]);
            if (!widget) throw Error(`missing suffix widget: ${name}`);
            widget.dispatchEvent(new MouseEvent('click', {bubbles: true}));
            return {side: i, at: byte(view, starts[i]), hidden: snapshot()};
        };
        try {
            const second = chunks[1];
            if (chunks.length !== 2 || second.toA !== starts[0] || second.toB !== starts[1] ||
                (second.fromA === second.toA) !== (empty === 0) || (second.fromB === second.toB) !== (empty === 1)) {
                throw Error(`expected a zero-width side at suffix start: ${name}`);
            }
            const rounds = [empty, 1 - empty].map(i => {
                pair.reconfigure({collapseUnchanged: zero});
                const hidden = snapshot();
                const step = expand(i);
                if (hidden.some(r => r.length !== 2) ||
                    step.hidden.some((r, side) => r.length !== (i === empty && side !== i ? 2 : 1))) {
                    throw Error(`unexpected peer expansion: ${name}`);
                }
                return {hidden, step};
            });
            if (pair.chunks !== chunks || views.some((view, i) => view.state.sliceDoc() !== docs[i])) {
                throw Error(`expansion changed comparison: ${name}`);
            }
            rows.push(JSON.stringify({name, docs, zero, rounds}));
        } finally {
            pair.destroy();
        }
    }
}
globalThis.nativeSupport = rows;
