// node crates/parity-tests/tests/fixtures/utf16_view_focus.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-view-focus.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), root);
    const {url} = install('@codemirror/view');
    const source = readFileSync(url, 'utf8');
    assert.ok(source.includes('function focusChangeTransaction(state, focus)'));
    writeFileSync(url, source + '\nexport { focusChangeTransaction, isFocusChange };\n');
    const {EditorState, Prec, Text} = await load('@codemirror/state');
    const {EditorView, focusChangeTransaction, isFocusChange} = await load('@codemirror/view');
    const calls = [];
    const units = s => Array.from({length: s.length}, (_, p) => s.charCodeAt(p));
    const provider = (name, condition, message) => EditorView.focusChangeEffect.of((state, focused) => {
        calls.push([name, focused, units(state.sliceDoc(0, 1)), state.selection.main.head]);
        return condition(focused) ? EditorView.announce.of(message) : null;
    });
    for (const name of ['gain', 'lose', 'no-provider-effect', 'filtered-effect']) {
        const state = EditorState.create({doc: Text.of(['\ud800x']), selection: {anchor: 1}, extensions: [
            provider('default', focused => name !== 'no-provider-effect' && focused, 'late\udc00'),
            Prec.high(provider('high', focused => name !== 'no-provider-effect' && !focused, '\ud800early')),
            name === 'filtered-effect' ? EditorState.transactionFilter.of(() => []) : [],
        ]});
        const focused = name !== 'lose';
        const tr = focusChangeTransaction(state, focused);
        console.log(JSON.stringify({name, focused, calls: calls.splice(0), transaction: !!tr,
            marker: !!tr?.annotation(isFocusChange), docChanged: !!tr?.docChanged, selectionSet: !!tr?.selection,
            messages: (tr?.effects || []).map(effect => units(effect.value))}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
