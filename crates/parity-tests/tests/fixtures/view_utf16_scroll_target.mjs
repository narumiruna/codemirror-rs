// Generate with capture_browser_fixture.mjs and the local pinned @codemirror/view archive.
import {EditorSelection, EditorState, StateEffect, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const lines = ['A😀\ud800B', 'C\udc00D'];
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const selection = ([anchor, head]) => EditorSelection.range(anchor, head);
const reveal = ([anchor, head, x, y, xMargin, yMargin]) =>
    EditorView.scrollIntoView(EditorSelection.range(anchor, head), {x, y, xMargin, yMargin});
const rows = [];
for (const [name, steps] of [
    ['explicit range maps through later steps of the same update', [
        {explicit: [[3, 2, 'center', 'end', 2, 8]]},
        {edit: [1, 1, [0x78, 0xdc00]]},
    ]],
    ['last explicit overrides an automatic backward caret', [
        {selection: [7, 2], scroll: true,
            explicit: [[2, 3, 'start', 'center', 2, 4], [7, 3, 'end', 'start', 3, 6]]},
    ]],
    ['automatic forward selection reveals its head', [{selection: [1, 3], scroll: true}]],
    ['automatic backward selection reveals its head', [{selection: [7, 2], scroll: true}]],
    ['oversized range clips before it maps through later deletions', [
        {explicit: [[20, 3, 'center', 'center', 3, 5]]},
        {edit: [0, 1, []]},
    ]],
    ['explicit request clips against starting document even after insertion', [
        {edit: [0, 0, [0xd800, 0xdc00, 0x61]], explicit: [[11, 2, 'start', 'end', 1, 1]]},
    ]],
    ['later automatic request overrides earlier explicit request', [
        {explicit: [[3, 2, 'center', 'end', 2, 8]]},
        {selection: [1, 4], scroll: true, edit: [1, 1, [0xdc00]]},
    ]],
    ['phrase reset discards the reveal', [
        {explicit: [[3, 2, 'center', 'end', 2, 8]], phrase: true},
    ]],
    ['no explicit or automatic request', [{selection: [1, 3], edit: [0, 1, []]}]],
]) {
    const targets = [];
    const view = new EditorView({doc: Text.of(lines), parent: document.body, extensions: [
        EditorView.cursorScrollMargin.of({x: 7, y: 11}),
        EditorView.scrollHandler.of((_, range, options) => {
            targets.push([range.anchor, range.head, options.x, options.y, options.xMargin, options.yMargin, range.assoc]);
            return true;
        }),
    ]});
    try {
        let state = view.state;
        const transactions = [];
        for (const step of steps) {
            const {edit, explicit, phrase, scroll} = step;
            const effects = (explicit ?? []).map(reveal);
            if (phrase) effects.push(StateEffect.appendConfig.of(EditorState.phrases.of({test: 'changed'})));
            const tr = state.update({
                changes: edit ? {from: edit[0], to: edit[1], insert: String.fromCharCode(...edit[2])} : undefined,
                selection: step.selection ? selection(step.selection) : undefined,
                effects, scrollIntoView: scroll,
            });
            transactions.push(tr);
            state = tr.state;
        }
        view.update(transactions);
        view.lineBlockAtHeight(0);
        rows.push(JSON.stringify({name, lines: lines.map(units), steps, targets}));
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows;
