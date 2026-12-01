// Run with a curl stub first on PATH to disable the pin loader's download fallback.
// node crates/parity-tests/tests/fixtures/lsp_completion_snippet_reuse.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-snippet-reuse-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {ViewPlugin, ViewUpdate} = await load('@codemirror/view');
    const {acceptCompletion, autocompletion, closeCompletion, completionStatus, nextSnippetField,
        startCompletion} = await load('@codemirror/autocomplete');
    const uri = 'file:///snippet.txt', doc = '😀\n  .pr!';
    const caret = doc.indexOf('!');
    const bytes = (text, offset) => Buffer.byteLength(text.slice(0, offset));
    const range = (line, start, end) => ({start: {line, character: start}, end: {line, character: end}});
    const cases = [
        {name: 'type-at-right-edge', from: caret, to: caret, insert: 'i', userEvent: 'input.type'},
        {name: 'backspace-inside', from: caret - 1, to: caret, insert: '', userEvent: 'delete.backward'},
        {name: 'invalid-filter', from: caret, to: caret, insert: '?', userEvent: 'input.type'},
        {name: 'incomplete-list', from: caret, to: caret, insert: 'i', userEvent: 'input.type', incomplete: true},
    ];
    const pin = name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    };
    console.log(JSON.stringify({pins: ['@codemirror/lsp-client', '@codemirror/autocomplete'].map(pin),
        uri, doc, caret: bytes(doc, caret)}));
    for (const {name, from, to, insert, userEvent, incomplete = false} of cases) {
        const response = {isIncomplete: incomplete, itemDefaults: {editRange: range(1, 2, 5), insertTextFormat: 2},
            items: [{label: '.print', textEditText: '.print(${1:対象}, $2)$0',
                additionalTextEdits: [{range: range(0, 0, 0), newText: 'ignored\n'}]}]};
        let receive;
        const requests = [];
        const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
        const client = new LSPClient();
        await client.connect({
            subscribe(callback) { receive = callback; },
            unsubscribe(callback) { assert.equal(receive, callback); },
            send(raw) {
                const message = JSON.parse(raw);
                if (message.method === 'initialize') {
                    reply(message.id, {capabilities: {completionProvider: {}}});
                } else if (message.method === 'textDocument/completion') {
                    requests.push(message.params);
                    reply(message.id, response);
                } else {
                    assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
                }
            },
        }).initializing;
        // Use the real completion plugin and state without rendering its tooltip.
        const extension = autocompletion({override: [serverCompletionSource], interactionDelay: 0});
        const completionPlugin = extension.find(item => item instanceof ViewPlugin);
        assert.ok(completionPlugin);
        const pluginSpec = client.plugin(uri, 'plaintext')[0][0].value;
        const plugins = new Map();
        const view = {
            state: EditorState.create({doc, selection: {anchor: caret}, extensions: [extension]}),
            plugin(type) { return plugins.get(type) ?? null; },
            dispatch: (...specs) => {
                const tr = view.state.update(...specs);
                const update = ViewUpdate.create(view, tr.state, [tr]);
                view.state = tr.state;
                for (const plugin of plugins.values()) plugin.update(update);
            },
        };
        const lsp = new LSPPlugin(view, pluginSpec.arg);
        plugins.set(pluginSpec.plugin, lsp);
        plugins.set(completionPlugin, completionPlugin.create(view));
        try {
            assert.ok(startCompletion(view));
            for (let i = 0; i < 80 && completionStatus(view.state) !== 'active'; i++)
                await new Promise(resolve => setTimeout(resolve, 5));
            assert.equal(completionStatus(view.state), 'active');
            view.dispatch({changes: {from, to, insert}, selection: {anchor: from + insert.length}, userEvent});
            const status = completionStatus(view.state);
            let accepted = null;
            if (acceptCompletion(view)) {
                const text = view.state.doc.toString();
                const selections = [];
                do {
                    selections.push(view.state.selection.ranges.map(({from, to}) => [bytes(text, from), bytes(text, to)]));
                } while (nextSnippetField(view));
                accepted = {text, selections};
            }
            const reused = name === 'type-at-right-edge' || name === 'backspace-inside';
            assert.equal(status, reused ? 'active' : 'pending');
            assert.equal(Boolean(accepted), reused);
            assert.equal(requests.length, 1);
            console.log(JSON.stringify({name, params: requests[0], response,
                edit: {from: bytes(doc, from), to: bytes(doc, to), insert}, accepted}));
        } finally {
            closeCompletion(view);
            lsp.destroy();
            await Promise.resolve();
            client.disconnect();
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
