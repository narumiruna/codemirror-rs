// Run in Chromium with an import map for the integrity-checked packages.
import {EditorView} from '@codemirror/view';
import {
    codeFolding, foldEffect, foldedRanges, foldService, toggleFold, unfoldCode, unfoldEffect,
} from '@codemirror/language';

const doc = 'pré (head)\n中 inside\nend\nlast';
const start = doc.indexOf('(');
const outer = {from: start, to: doc.indexOf('last')};
const inner = {from: start, to: doc.indexOf('end')};
const earlier = {from: 0, to: doc.indexOf('inside')};
const cases = [
    ['batch outer first', [[outer, inner]], 'unfoldCode', ''],
    ['batch inner first', [[inner, outer]], 'toggleFold', ''],
    ['add outer to inner, then map', [[inner], [outer]], 'toggleFold', '😀'],
    ['add inner to outer', [[outer], [inner]], 'unfoldCode', ''],
    ['an earlier start wins before a same-start tie', [[earlier, outer, inner]], 'toggleFold', ''],
];
const commands = {unfoldCode, toggleFold};
const encoder = new TextEncoder();
const bytes = (text, pos) => encoder.encode(text.slice(0, pos)).length;
const range = (text, {from, to}) => [bytes(text, from), bytes(text, to)];
const rows = [];
for (const [name, batches, command, insert] of cases) {
    const captured = [];
    let queries = 0;
    const view = new EditorView({
        doc, parent: document.body,
        extensions: [codeFolding(), foldService.of(() => { queries++; return null; })],
        dispatchTransactions(transactions, target) {
            for (const tr of transactions) {
                const text = tr.newDoc.toString();
                for (const effect of tr.effects) {
                    if (effect.is(unfoldEffect)) captured.push(['unfold', range(text, effect.value)]);
                    if (effect.is(EditorView.announce)) captured.push(['announce', effect.value]);
                }
            }
            target.update(transactions);
        },
    });
    for (const batch of batches) view.dispatch({effects: batch.map(item => foldEffect.of(item))});
    if (insert) view.dispatch({changes: {from: 0, insert}});
    view.measure();
    queries = 0;
    const steps = [];
    for (let i = 0; i < batches.flat().length + 1; i++) {
        const handled = commands[command](view);
        const cursor = foldedRanges(view.state).iter(), remaining = [];
        while (cursor.value) {
            remaining.push(range(view.state.doc.toString(), cursor));
            cursor.next();
        }
        remaining.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
        steps.push({handled, effects: captured.splice(0), remaining, queries});
        queries = 0;
    }
    view.destroy();
    rows.push({name, doc, batches: batches.map(batch => batch.map(item => range(doc, item))), command, insert, steps});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
