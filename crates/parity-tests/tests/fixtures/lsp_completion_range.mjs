// node crates/parity-tests/tests/fixtures/lsp_completion_range.mjs <archive-root>
// Capture the public completion source's range without a DOM or server process.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-range-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt';
    const items = [{label: 'replacement'}];
    const explicitRange = {start: {line: 1, character: 6}, end: {line: 1, character: 7}};
    const cases = [
        ['joined-symbol', 'header\n😀 a\u200d+b|!', items],
        ['joined-prefix', 'header\n😀 a\u200d+|bc!', items],
        ['joined-nonword', '.\u200d😀|!', items],
        ['combining-mark', 'a\u0301b|c!', items],
        ['astral-letter', '😀𐐷_name|.', items],
        ['punctuation', 'alpha. |!', items],
        ['explicit-default', 'header\n😀 a\u200d+b|!', {
            isIncomplete: false, itemDefaults: {editRange: explicitRange}, items,
        }],
        ['empty-list', 'header\n😀 a\u200d+b|!', []],
    ];
    let receive, request, result;
    const client = new LSPClient();
    const transport = {
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities: {completionProvider: {}}});
            } else if (message.method === 'textDocument/completion') {
                request = message;
                reply(message.id, result);
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    };
    const reply = (id, result) => queueMicrotask(() => {
        receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    });
    await client.connect(transport).initializing;
    try {
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri}));
        for (const [name, marked, response] of cases) {
            result = response;
            request = null;
            const pos = marked.indexOf('|');
            const doc = marked.replace('|', '');
            const state = EditorState.create({doc});
            const bytes = offset => Buffer.byteLength(state.sliceDoc(0, offset));
            // The source requires only state and the LSP plugin lookup from a view.
            const view = {state, plugin: () => plugin};
            const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
            try {
                const completion = await serverCompletionSource(new CompletionContext(state, pos, true, view));
                assert.equal(request.method, 'textDocument/completion');
                assert.equal(completion.options.length, Array.isArray(result) ? result.length : result.items.length);
                console.log(JSON.stringify({name, doc, caret: bytes(pos), params: request.params,
                    result, range: [bytes(completion.from), bytes(completion.to)]}));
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
