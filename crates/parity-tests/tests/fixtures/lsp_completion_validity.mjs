// Capture the pinned completion source's stock validity rule without a DOM.
// Usage: node lsp_completion_validity.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-validity-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt';
    const doc = 'header\n😀 item';
    const pos = {line: 1, character: 7};
    const values = ['', 'ab', 'A_0', 'ab\n', 'a b', 'é', '9_'];
    const sample = count => Array.from({length: count}, (_, i) => ({
        label: i === 1 ? '!second' : i === count - 1 ? '~last' : 'word',
    }));
    const cases = [
        ['word-only-array', [{label: 'word'}], values],
        ['literal-prefixes', [{label: '::name'}, {label: ':short'}, {label: '[.*]word'},
            {label: '\\escape'}, {label: '😀é7'}, {label: ' λ\tword'}, {label: '..'}],
        [...values, ':', ':x', '::y', ':::y', '[.*]x', '[axb]x', '\\x', '😀é0', '😀éé', ' λ\t9', '..0', '...0']],
        ['insertion-text-precedence', [
            {label: '!label', filterText: '?filter', insertText: '@insert', textEditText: '#edit',
                textEdit: {newText: '.text', range: {start: {line: 1, character: 3}, end: pos}}},
            {label: '%label', insertText: '-insert', textEditText: ':edit',
                textEdit: {newText: '', range: {start: {line: 1, character: 3}, end: pos}}},
            {label: '^label', insertText: '$insert', textEditText: ''},
            {label: '&label', insertText: ''},
        ], ['.a', '!a', '?a', '@a', '#a', ':a', '%a', '-a', '$a', '^a', '&a']],
        ['sample-50', sample(50), ['!x', '~x', 'x']],
        ['sample-51', sample(51), ['!x', '~x', 'x']],
        ['sample-52', sample(52), ['!x', '~x', 'x']],
        ['empty-complete', {isIncomplete: false, items: []}, values],
        ['incomplete', {isIncomplete: true, items: [{label: '.word'}]}, ['', 'word', '.word']],
    ];
    let receive, request, response;
    const client = new LSPClient();
    const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities: {completionProvider: {}}});
            } else if (message.method === 'textDocument/completion') {
                request = message;
                reply(message.id, response);
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    }).initializing;
    const state = EditorState.create({doc});
    const view = {state, plugin: () => plugin};
    const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
    try {
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, doc,
            caret: Buffer.byteLength(doc)}));
        for (const [name, result, inputs] of cases) {
            request = null;
            response = result;
            const completion = await serverCompletionSource(new CompletionContext(state, state.doc.length, true, view));
            assert.deepEqual(request.params, {position: pos, textDocument: {uri}, context: {triggerKind: 1}});
            assert.ok(completion.validFor === undefined || completion.validFor instanceof RegExp);
            const validity = inputs.map(text => [text, completion.validFor?.test(text) ?? null]);
            console.log(JSON.stringify({name, params: request.params, result, validity}));
        }
    } finally {
        plugin.destroy();
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
