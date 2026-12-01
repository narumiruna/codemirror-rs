// Run with a curl stub first on PATH to disable the pin loader's download fallback.
// node lsp_completion_reuse.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-reuse-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///fixture.txt';
    const doc = '😀\n// imports\n.pr\n';
    const caret = doc.indexOf('.pr') + 3;
    const bytes = (text, n) => Buffer.byteLength(text.slice(0, n));
    const range = (line, start, end) => ({start: {line, character: start}, end: {line, character: end}});
    const result = {isIncomplete: false, itemDefaults: {editRange: range(2, 0, 3)}, items: [{
        label: '.print', additionalTextEdits: [{range: range(1, 3, 10), newText: 'use print'}],
    }]};
    const cases = [
        ['extend-at-right-edge', false, [state => ({from: state.selection.main.head, insert: 'i'})]],
        ['backspace-inside', false, [state => ({from: state.selection.main.head - 1, to: state.selection.main.head})]],
        ['map-untouched-side-edit', false, [() => ({from: 0, insert: '新'}),
            state => ({from: state.selection.main.head, insert: 'i'})]],
        ['skip-touched-side-edit', false, [() => ({from: doc.indexOf('imports'), insert: 'new '}),
            state => ({from: state.selection.main.head, insert: 'i'})]],
        ['reject-nonmatching-input', false, [state => ({from: state.selection.main.head, insert: ' '})]],
        ['reject-incomplete-result', true, [state => ({from: state.selection.main.head, insert: 'i'})]],
    ];
    let receive, params, response;
    const client = new LSPClient();
    const reply = (id, value) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result: value})));
    await client.connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(receive, callback); },
        send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                reply(message.id, {capabilities: {completionProvider: {}}});
            } else if (message.method === 'textDocument/completion') {
                params = message.params;
                reply(message.id, response);
            } else {
                assert.ok(['initialized', 'textDocument/didOpen', 'textDocument/didClose'].includes(message.method));
            }
        },
    }).initializing;
    try {
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity,
            uri, doc, caret: bytes(doc, caret)}));
        for (const [name, isIncomplete, steps] of cases) {
            const view = {
                state: EditorState.create({doc, selection: {anchor: caret}}),
                plugin: () => plugin,
                dispatch(...specs) { this.state = this.state.update(...specs).state; },
            };
            const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
            try {
                response = {...result, isIncomplete};
                let completion = await serverCompletionSource(new CompletionContext(view.state, caret, true, view));
                assert.deepEqual(params, {position: {line: 2, character: 3}, textDocument: {uri}, context: {triggerKind: 1}});
                let {from, to} = completion;
                const changes = [];
                for (const step of steps) {
                    const edit = step(view.state);
                    const before = view.state.doc.toString();
                    changes.push({from: bytes(before, edit.from), to: bytes(before, edit.to ?? edit.from), insert: edit.insert ?? ''});
                    const tr = view.state.update({changes: edit});
                    // Match ActiveResult's endpoint associations. Exercise the stock
                    // result.map function to rebase the option's additional edits.
                    from = tr.changes.mapPos(from, -1);
                    to = tr.changes.mapPos(to, 1);
                    completion = completion.map(completion, tr.changes);
                    view.state = tr.state;
                }
                const reused = completion.validFor?.test(view.state.sliceDoc(from, to)) ?? false;
                let accepted = null;
                if (reused) {
                    const option = completion.options[0];
                    option.apply(view, option, from, to);
                    accepted = view.state.doc.toString();
                }
                console.log(JSON.stringify({name, params, response, changes, accepted}));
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
