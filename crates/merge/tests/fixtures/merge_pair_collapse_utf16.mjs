// Capture with capture_browser_fixture.mjs and the SHA-512-pinned npm packages.
import {MergeView} from '@codemirror/merge';
import {EditorState, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const units = text => text.split('').map(unit => unit.charCodeAt(0));
const one = {margin: 1, minSize: 2};
const zero = {margin: 0, minSize: 1};
const same = lines => [lines, lines];
const rows = [];

function record(name, lines, options, run, separators = ['\n', '\n']) {
    const pair = new MergeView({a: pane(0), b: pane(1), collapseUnchanged: options, parent: document.body});
    function pane(i) {
        return {doc: Text.of(lines[i]), extensions: [EditorState.lineSeparator.of(separators[i]),
            EditorState.changeFilter.of(tr => !tr.isUserEvent('blocked'))]};
    }
    const views = [pair.a, pair.b];
    function snapshot() {
        return views.map(({state}) => {
            const hidden = [];
            for (const set of state.facet(EditorView.decorations)) if (typeof set !== 'function') {
                set.between(0, state.doc.length, (from, to, value) => {
                    if (value.spec.widget?.type === 'collapsed-unchanged-code') hidden.push([from, to]);
                });
            }
            return {doc: state.doc.toJSON().map(units), hidden};
        });
    }
    const initial = snapshot(), steps = [];
    function step(op) { steps.push({...op, expected: snapshot()}); }
    const line = (side, n) => views[side].state.doc.line(n);
    function expand(side, at) {
        const view = views[side];
        const widget = [...view.dom.querySelectorAll('.cm-collapsedLines')].find(node => view.posAtDOM(node) === at);
        if (!widget) throw Error(`missing widget in ${name}: ${side}:${at}`);
        widget.click();
        step({expand: [side, at]});
    }
    function reset(collapse) {
        pair.reconfigure({collapseUnchanged: collapse});
        step({collapse});
    }
    function edit(side, edits) {
        const view = views[side], transactions = [];
        let next = view.state;
        for (const [from, to, insert, event] of edits) {
            const tr = next.update({changes: {from, to, insert: Text.of(insert)}, userEvent: event});
            transactions.push(tr);
            next = tr.state;
        }
        view.dispatch(transactions);
        step({edit: {side, transactions: edits.map(([from, to, insert, event]) =>
            ({from, to, insert: insert.map(units), event}))}});
    }
    try {
        run({line, expand, reset, edit});
        rows.push(JSON.stringify({name, separators: separators.map(units), options, initial, steps}));
    } finally {
        pair.destroy();
    }
}

const top = ['😀\r\nlead', '\ud800', 'before'];
const middle = ['near', 'read\nraw', '\udc01', 'stay'];
const tail = ['after', 'last\r', ''];
record('stored lines and independent positions', [
    [...top, 'old apples', ...middle, 'old oranges', ...tail],
    [...top, 'new plums', 'inserted', ...middle, 'new berries', ...tail],
], one, ({line, expand, reset, edit}) => {
    edit(0, [[line(0, 4).from, line(0, 4).to, ['longer \udfff']]]);
    edit(1, [[line(1, 4).from, line(1, 4).to, ['short']]]);
    edit(0, [[line(0, 6).from, line(0, 6).to, ['not accepted'], 'blocked']]);
    expand(1, line(1, 7).from);
    expand(0, line(0, 11).from);
    reset(one);
    reset({margin: 2, minSize: 2});
    reset({margin: 0, minSize: 3});
    reset(null);
}, ['\r\n', '::']);

record('empty document is one stored line', same(['']), zero, ({reset, expand}) => {
    expand(1, 0);
    reset({margin: 8, minSize: 2});
    reset(zero);
});
record('exact threshold at terminal empty line', same(['\ud800\n', '😀', '']), {margin: 8, minSize: 3}, ({reset}) => {
    reset({margin: 8, minSize: 4});
});
record('same flattened units but different stored lines', [['x\n😀', 'tail'], ['x', '😀', 'tail']],
    {margin: 8, minSize: 3}, ({expand, reset}) => {
        expand(1, 0);
        reset({margin: 8, minSize: 2});
    });
record('changed unterminated EOF', [['before', 'OLD'], ['before', 'NEW']], zero, ({line, reset, edit}) => {
    reset(zero);
    edit(1, [[line(1, 2).from, line(1, 2).to, ['newer']]]);
});
record('expansion at the start of an empty chunk does not apply its offset', [
    ['head😀', 'old', 'common 1', 'common 2', 'common 3', 'after \ud800', 'keep', 'last'],
    ['head😀', 'new words', 'common 1', 'common 2', 'common 3', 'inserted 🍋', 'after \ud800', 'keep', 'last'],
], null, ({line, reset, expand}) => {
    const options = {margin: 0, minSize: 2};
    reset(options);
    expand(0, line(0, 6).from);
    reset(options);
    expand(1, line(1, 7).from);
});
record('preserve expansions across a net-empty batch', same(['\ud800', '']), zero, ({edit, expand}) => {
    expand(0, 0);
    edit(0, [[1, 1, ['😀']], [1, 3, ['']]]);
});
record('drop an intermediate point when the next edit deletes before it', [
    ['head', 'old', 'near', '\ud800', '\udc00'], ['head', 'new', 'near', '\ud800', '\udc00'],
], one, ({line, edit}) => {
    const start = line(0, 4).from;
    edit(0, [[start, line(0, 5).to, ['']], [line(0, 3).from, start, ['near', '\ud800', '\udc00']],
        [line(0, 2).from, line(0, 2).to, ['new']]]);
});
record('map to a point and prune against final chunks', [
    ['head', 'old', 'near', '\ud800', '\udc00'], ['head', 'new', 'near', '\ud800', '\udc00'],
], one, ({line, edit}) => {
    const start = line(1, 4).from;
    const end = line(1, 5).to;
    edit(1, [[start, end, ['']], [start, start, ['\ud800', '\udc00']]]);
    edit(0, [[line(0, 4).from, line(0, 5).to, ['']]]);
});
// The native API clamps zero to one. The pin can try to read line zero
// when minSize=0 admits the empty gap before a first-line change.
try {
    const pair = new MergeView({a: {doc: 'old\nkeep'}, b: {doc: 'new\nkeep'},
        collapseUnchanged: {margin: 0, minSize: 0}});
    pair.destroy();
    throw Error('expected a zero-minimum error');
} catch (error) {
    if (!(error instanceof RangeError) || !/line number 0/.test(error.message)) throw error;
}

globalThis.nativeSupport = rows;
