// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView, getChunks} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const rows = [];
const encoder = new TextEncoder();
for (const [name, separator] of [['LF', '\n'], ['CRLF', '\r\n']]) {
    const docs = [
        ['head😀', 'start', 'old apples', 'read', 'keep', 'stay', 'old oranges', 'after', 'last🦀', ''],
        ['head😀', 'start', 'new plums', 'inserted', 'read', 'keep', 'stay', 'new berries', 'after', 'last🦀', ''],
    ].map(lines => lines.join(separator));
    const zero = {margin: 0, minSize: 2};
    const context = {margin: 1, minSize: 2};
    const pane = (doc, needle) => ({
        doc,
        extensions: EditorState.lineSeparator.of(separator),
        selection: {anchor: doc.split(separator).join('\n').indexOf(needle)},
    });
    const steps = [
        {collapse: zero},
        {expand: 'b', line: 'read'},
        {expand: 'a', line: 'after'},
        {collapse: zero},
        {edit: 'new berries', insert: 'new pears'},
        {collapse: context},
        {collapse: null},
        {collapse: zero},
    ];
    const pair = new MergeView({a: pane(docs[0], 'old apples'), b: pane(docs[1], 'new berries'),
        collapseUnchanged: zero, parent: document.body});
    let previous = pair.chunks;
    function snapshot() {
        const panes = [pair.a, pair.b].map(view => {
            const state = view.state;
            if (getChunks(state).chunks !== pair.chunks) throw Error('chunks not shared');
            const byte = pos => encoder.encode(state.sliceDoc(0, pos)).length;
            const hidden = [];
            for (const set of state.facet(EditorView.decorations)) {
                if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
                    if (deco.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([byte(from), byte(to)]);
                });
            }
            return {doc: state.sliceDoc(), head: byte(state.selection.main.head), hidden};
        });
        const kept = previous === pair.chunks;
        previous = pair.chunks;
        return {panes, kept};
    }
    try {
        const initial = snapshot();
        for (const step of steps) {
            if ('collapse' in step) pair.reconfigure({collapseUnchanged: step.collapse});
            if (step.expand) {
                const view = pair[step.expand];
                const at = view.state.doc.toString().indexOf(step.line);
                const widget = [...view.dom.querySelectorAll('.cm-collapsedLines')]
                    .find(node => view.posAtDOM(node) === at);
                if (!widget) throw Error(`missing collapsed widget at ${step.line}`);
                widget.dispatchEvent(new MouseEvent('click', {bubbles: true}));
            }
            if (step.edit) {
                const from = pair.b.state.doc.toString().indexOf(step.edit);
                pair.b.dispatch({changes: {from, to: from + step.edit.length, insert: step.insert}});
            }
            step.expected = snapshot();
        }
        const counts = [initial, ...steps.map(step => step.expected)]
            .map(({panes}) => panes.map(({hidden}) => hidden.length).join(''));
        if (counts.join() !== '11,33,22,11,33,11,11,00,33') throw Error(`unexpected collapse counts: ${counts}`);
        rows.push(JSON.stringify({name, zero, initial, steps}));
    } finally {
        pair.destroy();
    }
}
globalThis.nativeSupport = rows;
