// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs.
import {MergeView, uncollapseUnchanged} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byte = (state, at) => encoder.encode(state.sliceDoc(0, at)).length;
const collapse = {margin: 1, minSize: 2};
const suffix = 'keep one';
const insert = 'ripe 🍊 ';
const cases = [
    ['effect only in A', 'a', '\n', false, [[false, 'prefix']], [1, 2]],
    ['nonmatching effect in B', 'b', '\r\n', false, [[false, 'interior']], [2, 2]],
    ['effect at the mapped start in B', 'b', '\r\n', false, [[true, 'suffix']], [2, 1]],
    ['effect before a later edit in A', 'a', '\n', false, [[false, 'suffix'], [true, null]], [1, 2]],
    ['effect after an earlier edit in B', 'b', '\r\n', false, [[true, null], [false, 'suffix']], [2, 1]],
    ['effect remapped by a change filter in B', 'b', '\r\n', true, [[true, 'suffix']], [2, 1]],
    ['multiple effects in A', 'a', '\r\n', false, [[false, 'both']], [0, 2]],
];

globalThis.nativeSupport = cases.map(([name, side, separator, rejectChanges, steps, counts]) => {
    const panes = ['old', 'new'].map(word => ({
        doc: ['head 😀', 'keep pre', 'before', `${word} fruit`, 'context 🦀', suffix, 'keep two', 'last keep'].join(separator),
        extensions: [EditorState.lineSeparator.of(separator), rejectChanges && EditorState.changeFilter.of(() => false) || []],
    }));
    const pair = new MergeView({a: panes[0], b: panes[1], collapseUnchanged: collapse, parent: document.body});
    const view = pair[side];
    const snapshot = () => [pair.a, pair.b].map(({state}) => {
        const hidden = [];
        for (const set of state.facet(EditorView.decorations)) {
            if (typeof set !== 'function') set.between(0, state.doc.length, (from, to, deco) => {
                if (deco.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([byte(state, from), byte(state, to)]);
            });
        }
        return {doc: state.sliceDoc(), hidden};
    });
    try {
        const initial = snapshot();
        if (initial.some(pane => pane.hidden.length !== 2)) throw Error(`${name}: expected two folds per pane`);
        const oldChunks = pair.chunks;
        const transactions = [];
        const drafts = [];
        let state = view.state;
        for (const [edit, expand] of steps) {
            const draft = {edit: null, effects: []};
            const tail = state.doc.toString().indexOf(suffix);
            const at = state.doc.toString().indexOf('fruit');
            const positions = [];
            if (edit) draft.edit = [byte(state, at), insert];
            if (expand === 'prefix' || expand === 'both') positions.push(0);
            if (expand === 'interior') positions.push(1);
            draft.effects.push(...positions);
            if (expand === 'suffix' || expand === 'both') {
                positions.push(tail + (edit ? insert.length : 0));
                draft.effects.push(byte(state, tail) + (edit ? encoder.encode(insert).length : 0));
            }
            const tr = state.update({
                changes: edit ? {from: at, insert} : undefined,
                effects: positions.map(pos => uncollapseUnchanged.of(pos)),
            });
            transactions.push(tr);
            drafts.push(draft);
            state = tr.state;
        }
        view.dispatch(transactions);
        const final = snapshot();
        if (final.some((pane, i) => pane.hidden.length !== counts[i])) throw Error(`${name}: unexpected folds`);
        if (pair.chunks.length !== 1) throw Error(`${name}: expected one chunk`);
        return JSON.stringify({name, side, collapse, rejectChanges, drafts, initial, final, keptChunks: oldChunks === pair.chunks});
    } finally {
        pair.destroy();
    }
});
