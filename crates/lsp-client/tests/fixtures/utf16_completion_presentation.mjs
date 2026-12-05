// node utf16_completion_presentation.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-completion-presentation-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext, pickedCompletion} = await load('@codemirror/autocomplete');
    const {serverCompletionSource} = await load('@codemirror/lsp-client');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///memory/completion-presentation';
    const units = text => text === undefined ? null : text.split('').map(unit => unit.charCodeAt(0));
    const documentation = doc => doc === undefined ? null : typeof doc === 'string' ?
        {kind: 'string', value: units(doc)} : {kind: doc.kind, value: units(doc.value)};
    const meta = option => ({label: units(option.label), display: units(option.displayLabel),
        type: option.type || null, sort: units(option.sortText), detail: units(option.detail),
        info: typeof option.info === 'function'});
    const items = [
        {label: 'first😀\ud800', filterText: 'x\udc00', sortText: 'a\ud801', detail: '文\udfff',
            kind: 3, documentation: 'bare\udc00'},
        {label: 'snippet\ud800', filterText: 'code', sortText: '\uFEFF', detail: ' ', kind: 4,
            insertTextFormat: 2, insertText: '${1:v}', documentation: {kind: 'markdown', value: ''}},
        {label: 'empty fields', filterText: '', sortText: '', detail: '', kind: 999, documentation: ''},
        {label: 'empty markup', kind: 0, documentation: {kind: 'plaintext', value: ''}},
        {label: 'markdown', kind: 19, documentation: {kind: 'markdown', value: '**literal**\ud800'}},
        ...Array.from({length: 25}, (_, i) => ({label: `kind${i + 1}`, kind: i + 1})),
    ];
    let documentInput, tr;
    // Capture the argument to the renderer. Do not render untrusted content.
    globalThis.document = {createElement: () => ({})};
    const state = EditorState.create({doc: 'x', selection: {anchor: 1}});
    const plugin = {uri, toPosition: character => ({line: 0, character}), client: {
        hasCapability: method => method === 'completionProvider', sync() {},
        request(method) {
            assert.equal(method, 'textDocument/completion');
            return Promise.resolve(items);
        },
    }, docToHTML(doc) { documentInput = doc; return ''; }};
    const view = {state, plugin: () => plugin, dispatch(...specs) { tr = state.update(...specs); }};
    const result = await serverCompletionSource(new CompletionContext(state, 1, true, view));
    console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri}));
    for (const [index, item] of items.entries()) {
        const option = result.options[index];
        documentInput = undefined;
        option.info?.();
        let picked = null;
        if (typeof option.apply === 'function') {
            tr = null;
            option.apply(view, option, result.from, result.to);
            picked = meta(tr.annotation(pickedCompletion));
        }
        console.log(JSON.stringify({item: {...item, label: units(item.label), filterText: units(item.filterText),
            sortText: units(item.sortText), detail: units(item.detail), insertText: units(item.insertText),
            documentation: documentation(item.documentation)},
            itemJSON: JSON.stringify(item), option: meta(option), documentInput: documentation(documentInput), picked}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
