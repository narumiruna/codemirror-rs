// Run with capture_browser_fixture.mjs and the SHA-512-pinned state, view, and language packages.
import {EditorSelection, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {foldEffect, foldedRanges, foldService, toggleFold, unfoldEffect} from '@codemirror/language';

const lines = ['猫 pre', 'open 😀 {', '  child', '}', 'tail', 'open [', '  second 😀', ']', 'end'];
const mixed = ['\r\n', '\r', '\n', '\r', '\r\n', '\n', '\r\n', '\n'];
const rows = [];
for (const [name, breaks, selected] of [
    ['mixed-opening', mixed, [2]],
    ['mixed-backtrack', mixed, [3]],
    ['mixed-multiple', mixed, [3, 7]],
    ['mixed-miss', mixed, [5]],
    ['crlf-control', Array(8).fill('\r\n'), [3]],
    ['lf-control', Array(8).fill('\n'), [3]],
]) {
    const doc = lines.map((line, i) => line + (breaks[i] ?? '')).join('');
    const offsets = [0];
    let bytes = 0;
    for (const part of doc.match(/\r\n|[^]/gu)) {
        if (part.length === 2 && part !== '\r\n') offsets.push(null);
        offsets.push(bytes += new TextEncoder().encode(part).length);
    }
    const range = ({from, to}) => [offsets[from], offsets[to]];
    const normalized = EditorState.create({doc}).doc;
    const heads = selected.map(n => normalized.line(n).from);
    const rules = [[2, 4], [6, 8]].map(([opening, closing]) => {
        const line = normalized.line(opening);
        return {line, fold: {from: line.to, to: normalized.line(closing).from}};
    });
    const queries = [], effects = [], steps = [];
    let capturing = false;
    const state = EditorState.create({
        doc,
        selection: EditorSelection.create(heads.map(head => EditorSelection.cursor(head))),
        extensions: [EditorState.allowMultipleSelections.of(true), foldService.of((_state, from, to) => {
            if (capturing) queries.push(range({from, to}));
            return rules.find(({line}) => line.from === from && line.to === to)?.fold ?? null;
        })],
    });
    const view = new EditorView({state, parent: document.body, dispatchTransactions(trs, view) {
        if (capturing) {
            for (const tr of trs) for (const effect of tr.effects) {
                if (effect.is(foldEffect)) effects.push(['fold', range(effect.value)]);
                if (effect.is(unfoldEffect)) effects.push(['unfold', range(effect.value)]);
                if (effect.is(EditorView.announce)) effects.push(['announce', effect.value]);
            }
        }
        view.update(trs);
    }});
    view.measure();
    for (let i = 0; i < 2; i++) {
        capturing = true;
        const handled = toggleFold(view);
        capturing = false;
        const folds = [];
        for (const cursor = foldedRanges(view.state).iter(); cursor.value; cursor.next()) folds.push(range(cursor));
        steps.push({handled, queries: queries.splice(0), effects: effects.splice(0), folds,
            heads: view.state.selection.ranges.map(({head}) => offsets[head])});
        view.measure();
    }
    view.destroy();
    rows.push({name, doc, heads: heads.map(head => offsets[head]),
        rules: rules.map(({line, fold}) => [range(line), range(fold)]), steps});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
