// Capture the configured completion source with an in-memory peer. No DOM or server process.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-word-chars-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt';
    const doc = '😀 pre-fix!\n😀 pre-fix!\n--!';
    const scope = new Compartment();
    const wordChars = '-';
    const configured = EditorState.languageData.of((state, pos) =>
        state.doc.lineAt(pos).number !== 2 ? [{wordChars}] : []);
    const view = {state: EditorState.create({doc, extensions: scope.of(configured)}), plugin: () => plugin};
    let receive, request, onRequest;
    const client = new LSPClient();
    const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
    const capabilities = {completionProvider: {}, textDocumentSync: 2};
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities});
            } else if (message.method === 'textDocument/completion') {
                request = message;
                onRequest();
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    }).initializing;
    const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
    try {
        const implicit = [{label: 'replacement'}];
        const explicit = {start: {line: 0, character: 7}, end: {line: 0, character: 10}};
        const first = doc.indexOf('fix') + 1, second = doc.lastIndexOf('fix') + 1;
        const cases = [
            ['configured', first, implicit],
            ['out-of-scope', second, implicit],
            ['punctuation-only', doc.indexOf('--') + 1, implicit],
            ['first-item-range', first, [{label: 'replacement', textEdit: {range: explicit, newText: 'replacement'}}]],
            ['list-default-range', first, {items: implicit, isIncomplete: false, itemDefaults: {editRange: explicit}}],
            ['empty-list', first, []],
            ['reconfigured-before-reply', first, implicit, true],
            ['after-reconfigure', first, implicit],
        ];
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity,
            uri, doc, wordChars, excludedLine: 2, capabilities}));
        for (const [name, caret, result, removeWordChars = false] of cases) {
            const state = view.state;
            const bytes = pos => Buffer.byteLength(state.sliceDoc(0, pos));
            onRequest = () => {
                if (removeWordChars)
                    view.state = state.update({effects: scope.reconfigure([])}).state;
                reply(request.id, result);
            };
            const completion = await serverCompletionSource(new CompletionContext(state, caret, true, view));
            assert.equal(request.method, 'textDocument/completion');
            console.log(JSON.stringify({name, caret: bytes(caret), removeWordChars, result, params: request.params,
                range: [bytes(completion.from), bytes(completion.to)], count: completion.options.length}));
        }
    } finally {
        plugin.destroy();
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
