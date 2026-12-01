// Exercise the pinned completion source with an in-memory JSON-RPC peer.
// Usage: node lsp_completion_trigger.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-trigger-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt';
    const capabilities = {completionProvider: {triggerCharacters: ['.', '_', '7', 'λ', '\u0301', '🦀', '𐐀', '::']}};
    const prefix = 'head\n😀 ';
    const cases = [
        ['ascii-identifier', 'a'],
        ['configured-underscore', '_'],
        ['configured-digit', '7'],
        ['configured-punctuation', '.'],
        ['configured-bmp-letter', 'λ'],
        ['configured-combining-mark', 'a\u0301'],
        ['unconfigured-digit', '8'],
        ['unconfigured-punctuation', '-'],
        ['unconfigured-bmp-letter', 'é'],
        ['configured-multiple-units', '::'],
        ['configured-astral-symbol', '🦀'],
        ['configured-astral-letter', '𐐀'],
        ['explicit-after-configured-trigger', '.', true],
        ['explicit-after-astral-trigger', '🦀', true],
    ];
    let receive, request;
    const client = new LSPClient();
    const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities});
            } else if (message.method === 'textDocument/completion') {
                assert.equal(request, null);
                request = message;
                reply(message.id, []);
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    }).initializing;
    try {
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, capabilities}));
        for (const [name, suffix, explicit = false] of cases) {
            const doc = prefix + suffix;
            const state = EditorState.create({doc});
            const view = {state, plugin: () => plugin};
            const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
            try {
                request = null;
                const pos = state.doc.length;
                await serverCompletionSource(new CompletionContext(state, pos, explicit, view));
                console.log(JSON.stringify({name, doc, caret: Buffer.byteLength(doc), explicit,
                    params: request?.params ?? null}));
            } finally {
                plugin.destroy();
            }
        }
    } finally {
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
