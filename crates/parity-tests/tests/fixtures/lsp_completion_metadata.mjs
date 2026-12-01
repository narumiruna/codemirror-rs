// node crates/parity-tests/tests/fixtures/lsp_completion_metadata.mjs <archive-root>
// Capture completion option metadata without a DOM, editor edits, or a server.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-metadata-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt', doc = '😀 f';
    const cases = [
        ['metadata', [
            {label: 'ƒ(λ)', filterText: 'find', sortText: '01', detail: '→ λ', kind: 3,
                documentation: '**literal**'},
            {label: 'fallback', filterText: '', sortText: '', detail: '', documentation: ''},
            {label: 'spaces', filterText: ' ', sortText: ' ', detail: ' ', documentation: ' '},
            {label: 'blank markup', documentation: {kind: 'plaintext', value: ''}},
            {label: 'optional fields absent'},
        ]],
        ['kinds', Array.from({length: 28}, (_, kind) => ({label: `Kind ${kind}`, kind}))],
    ];
    let receive, response;
    const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    const client = new LSPClient();
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(callback, receive); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities: {completionProvider: {}}});
            } else if (message.method === 'textDocument/completion') {
                assert.deepEqual(message.params, {position: {line: 0, character: 4},
                    textDocument: {uri}, context: {triggerKind: 1}});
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
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity,
            uri, doc, caret: Buffer.byteLength(doc)}));
        for (const [name, result] of cases) {
            response = result;
            const completion = await serverCompletionSource(new CompletionContext(state, state.doc.length, true, view));
            const options = completion.options.map(option => ({label: option.label, displayLabel: option.displayLabel,
                sortText: option.sortText ?? null, detail: option.detail ?? null,
                kind: option.type || null, hasInfo: typeof option.info === 'function'}));
            console.log(JSON.stringify({name, result, options}));
        }
    } finally {
        plugin.destroy();
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
