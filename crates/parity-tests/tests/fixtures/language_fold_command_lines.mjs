// Run with capture_browser_fixture.mjs and the pinned @codemirror/language package.
import {EditorSelection, EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {
    codeFolding, foldAll, foldCode, foldEffect, foldedRanges, foldService, unfoldAll, unfoldCode, unfoldEffect,
} from '@codemirror/language';

const lines = ['猫 lead', 'open 😀 {', '  child', '}', 'gap', 'open [', '  second 😀', ']', 'tail', ''];
const mixed = ['\r\n', '\r', '\n', '\r', '\r\n', '\r', '\r\n', '\n', '\r'];
const commands = {foldCode, unfoldCode, foldAll, unfoldAll};
const encoder = new TextEncoder();
const rows = [];
for (const [name, breaks, selected, actions, seeded = false] of [
    ['mixed selected', mixed, [1, 2, 6], ['foldCode', 'foldCode', 'foldCode', 'unfoldCode', 'unfoldCode']],
    ['mixed all', mixed, [5], ['foldAll', 'foldAll', 'unfoldAll', 'unfoldAll']],
    ['mixed unfold', mixed, [4, 8], ['unfoldCode'], true],
    ['CRLF selected', Array(9).fill('\r\n'), [2, 6], ['foldCode', 'foldCode', 'unfoldCode']],
    ['LF all', Array(9).fill('\n'), [5], ['foldAll', 'unfoldAll']],
]) {
    const doc = lines.map((line, i) => line + (breaks[i] ?? '')).join('');
    const offsets = [0];
    let bytes = 0;
    for (const part of doc.match(/\r\n|[^]/gu)) {
        if (part.length === 2 && part !== '\r\n') offsets.push(null);
        offsets.push(bytes += encoder.encode(part).length);
    }
    const range = ({from, to}) => [offsets[from], offsets[to]];
    const normalized = EditorState.create({doc}).doc;
    const heads = selected.map(number => normalized.line(number).from);
    const rules = [[2, 4], [6, 8]].map(([opening, closing]) => {
        const line = normalized.line(opening);
        return {line, fold: {from: line.to, to: normalized.line(closing).from}};
    });
    const queries = [], effects = [], steps = [];
    let capturing = false;
    const initial = seeded ? rules.map(({fold}) => fold) : [];
    const state = EditorState.create({
        doc,
        selection: EditorSelection.create(heads.map(head => EditorSelection.cursor(head))),
        extensions: [EditorState.allowMultipleSelections.of(true), seeded ? codeFolding() : [], foldService.of((_state, from, to) => {
            if (capturing) queries.push(range({from, to}));
            return rules.find(({line}) => line.from === from && line.to === to)?.fold ?? null;
        })],
    });
    const view = new EditorView({state, parent: document.body, dispatchTransactions(transactions, view) {
        if (capturing) {
            for (const tr of transactions) for (const effect of tr.effects) {
                if (effect.is(foldEffect)) effects.push(['fold', range(effect.value)]);
                if (effect.is(unfoldEffect)) effects.push(['unfold', range(effect.value)]);
                if (effect.is(EditorView.announce)) effects.push(['announce', effect.value]);
            }
        }
        view.update(transactions);
    }});
    try {
        if (initial.length) view.dispatch({effects: initial.map(fold => foldEffect.of(fold))});
        for (const action of actions) {
            view.measure();
            capturing = true;
            const handled = commands[action](view);
            capturing = false;
            const folds = [];
            for (const cursor = foldedRanges(view.state).iter(); cursor.value; cursor.next()) folds.push(range(cursor));
            steps.push({action, handled, queries: queries.splice(0), effects: effects.splice(0), folds,
                heads: view.state.selection.ranges.map(({head}) => offsets[head])});
        }
    } finally {
        view.destroy();
    }
    rows.push({name, doc, heads: heads.map(head => offsets[head]), initial: initial.map(range),
        rules: rules.map(({line, fold}) => [range(line), range(fold)]), steps});
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
