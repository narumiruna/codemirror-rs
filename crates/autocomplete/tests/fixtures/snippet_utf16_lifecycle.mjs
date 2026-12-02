// Run with Node 22.14+ and the directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node snippet_utf16_lifecycle.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'snippet-utf16-lifecycle-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorSelection, EditorState, Text} = await load('@codemirror/state');
    const {indentUnit} = await load('@codemirror/language');
    const {snippet, nextSnippetField, prevSnippetField, clearSnippet, hasNextSnippetField,
        hasPrevSnippetField} = await load('@codemirror/autocomplete');
    const units = text => text.split('').map(ch => ch.charCodeAt(0).toString(16)).join(',');
    const lines = doc => doc.toJSON().map(units).join('|');
    const sel = selection => selection
        ? `${selection.mainIndex}:${selection.ranges.map(r => `${r.anchor},${r.head}`).join(';')}`
        : '-';
    const selection = (ranges, main = 0) => EditorSelection.create(ranges.map(([a, h]) =>
        EditorSelection.range(a, h)), main);
    const row = (...values) => console.log(values.join('\t'));
    const insert = (from, to, template) => ['insert', `${from}:${to}:${units(template)}`, editor =>
        snippet(template)(editor, null, from, to)];
    const replace = text => ['replace', units(text), editor =>
        editor.dispatch(editor.state.update(editor.state.replaceSelection(Text.of([text]))))];
    const change = (from, to, text) => ['change', `${from}:${to}:${units(text)}`, editor =>
        editor.dispatch(editor.state.update({changes: {from, to, insert: Text.of([text])}}))];
    const select = (anchor, head = anchor) => ['select', `${anchor},${head}`, editor =>
        editor.dispatch(editor.state.update({selection: EditorSelection.single(anchor, head)}))];
    const command = (name, run) => [name, '-', run];
    const next = command('next', nextSnippetField), prev = command('prev', prevSnippetField);
    const clear = command('clear', clearSnippet);
    const cases = [
        {name: 'linked', doc: [' \r\n😀goTAIL\udfff', 'raw\nline\ud800'], sep: '||', indent: '\t',
            initial: [[11, 7], [13, 13]], steps: [
                insert(5, 7, '${2:🦀}\r\n\t${1:名} / #{1:é}${0}'), prev,
                replace('\ud800x\udfff'), change(4, 4, 'é'), next, prev, next, next, next, clear,
            ]},
        {name: 'split-surrogate', doc: ['\ud800😀!\udfff'], initial: [[2, 2]], steps: [
            insert(2, 2, '${1:😀}|${2}|${0}'), change(2, 2, '\ud800'), change(5, 5, '\udfff'),
            next, prev, select(4, 3), select(0), next,
        ]},
        {name: 'deleted-inactive-boundary', doc: ['xyz'], initial: [[2, 2]], steps: [
            insert(1, 2, '${1:a}/${2:b}/${0}'), change(2, 4, ''), next, clear,
        ]},
        {name: 'clear-and-restart', doc: ['  x'], initial: [[3, 3]], steps: [
            insert(2, 3, '${1:b}\n${2:c}\n${0}'), next, clear, prev, clear,
            insert(3, 3, '${1:z}${0}'), next,
        ]},
        {name: 'reject-insertion', doc: ['xyz'], initial: [[2, 2]], mode: 'reject', steps: [
            insert(1, 2, '${1:a}-${2:b}${0}'), next, clear,
        ]},
        {name: 'one-stop', doc: ['😀 x'], initial: [[4, 4]], steps: [
            insert(3, 4, '${name}-#{name}'), next, clear,
            insert(12, 12, '${1:Q}${0}'), next,
        ]},
        {name: 'single-selection', doc: [' \u0085ind'], initial: [[5, 5]], mode: 'single', steps: [
            insert(5, 5, '${1:p}${1:q}\n\t${2:x}\n${0}'), replace('長'), next, prev, next, next,
        ]},
        {name: 'read-only-direct', doc: ['\rX', '😀'], sep: '\r\n', initial: [[2, 2]], mode: 'readonly',
            steps: [insert(1, 2, '\n\t${1:s}${0}'), next, insert(4, 4, 'plain'), clear]},
    ];
    for (const {name, doc, sep = '', indent = '  ', initial, steps, mode = 'multi'} of cases) {
        const extensions = [EditorState.allowMultipleSelections.of(mode !== 'single'), indentUnit.of(indent)];
        if (sep) extensions.push(EditorState.lineSeparator.of(sep));
        if (mode === 'reject') extensions.push(EditorState.changeFilter.of(() => false));
        if (mode === 'readonly') extensions.push(EditorState.readOnly.of(true));
        let state = EditorState.create({doc: Text.of(doc), selection: selection(initial), extensions});
        let tx;
        const editor = {
            get state() { return state; },
            dispatch(transaction) { tx = transaction; state = transaction.state; },
        };
        row('case', name, mode, units(sep), units(indent), lines(state.doc), sel(state.selection));
        for (const [action, arg, run] of steps) {
            tx = undefined;
            const handled = run(editor);
            if (typeof handled === 'boolean') assert.equal(handled, !!tx, `${name}: ${action}`);
            row(action, arg, tx ? Number(tx.scrollIntoView) : '-', tx?.effects.length ?? '-',
                sel(tx?.selection), lines(state.doc), sel(state.selection),
                Number(hasNextSnippetField(state)), Number(hasPrevSnippetField(state)));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
