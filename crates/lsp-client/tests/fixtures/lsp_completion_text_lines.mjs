// node crates/lsp-client/tests/fixtures/lsp_completion_text_lines.mjs <populated-archive-root>
// Use the local SHA-512 pins. For offline replay, expose tar and gzip but not curl on PATH.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-text-lines-')));
try {
    const name = '@codemirror/lsp-client';
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext, insertCompletionText} = await load('@codemirror/autocomplete');
    const pin = pins.get(name);
    const uri = 'file:///memory/completion.txt';
    const capabilities = {completionProvider: {triggerCharacters: ['.']}, textDocumentSync: 2};
    const range = (line, from, to) => ({start: {line, character: from}, end: {line, character: to}});
    const defaults = (editRange, textEditText) => ({isIncomplete: false, itemDefaults: {editRange},
        items: [{label: 'replacement', textEditText}]});
    const bytes = (doc, offset) => Buffer.byteLength(doc.sliceString(0, offset));
    console.log(JSON.stringify({package: `${name}@${pin.version}`, integrity: pin.integrity, uri, capabilities}));

    for (const step of [
        {name: 'automatic-text-edit', lines: ['pre😀\r', 'é\r\n😀obj.', 'tail'], line: 2, explicit: false,
            beforeReply: '猫\n', beforeApply: '!', result: [{label: 'replacement',
                textEdit: {range: range(1, 5, 9), newText: 'object'},
                additionalTextEdits: [{range: range(0, 3, 6), newText: 'β'}]}]},
        // The caret and edit end are between a content CR and a stored break.
        {name: 'manual-default', lines: ['tag😀\r', 'tail'], line: 1, explicit: true,
            beforeRequest: 'λ', result: defaults(range(0, 4, 7), 'updated')},
        // An embedded LF is content, so this edit is single-line.
        {name: 'automatic-identifier', lines: ['prefix', 'p\n😀ab', 'tail'], line: 2, explicit: false,
            result: defaults(range(1, 0, 6), 'updated')},
        {name: 'raw-string', doc: 'pre😀\nobj.', line: 2, explicit: false,
            result: [{label: 'replacement', textEdit: {range: range(1, 0, 4), newText: 'object'}}]},
    ]) {
        const {name, lines, doc, line, explicit, beforeRequest, beforeReply, beforeApply, result} = step;
        let receive;
        const wire = [];
        const {promise: requested, resolve: onRequest} = Promise.withResolvers();
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        const client = new LSPClient();
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            switch (message.method) {
            case 'initialize': queueMicrotask(() => reply(message.id, {capabilities})); break;
            case 'initialized': case 'textDocument/didClose': break;
            case 'textDocument/didOpen': case 'textDocument/didChange': wire.push(message); break;
            case 'textDocument/completion': onRequest(message); break;
            default: assert.fail(`unexpected method: ${message.method}`);
            }
        }}).initializing;

        // Supply a minimal view to the stock plugin and completion source.
        const view = {
            state: EditorState.create({doc: lines ? Text.of(lines) : doc}),
            plugin: () => plugin,
            dispatch(...specs) {
                const tr = this.state.update(...specs);
                this.state = tr.state;
                plugin.update(tr);
                return tr.changes;
            },
        };
        const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
        const prepend = insert => insert ? view.dispatch({changes: {from: 0, insert}}) : null;
        try {
            prepend(beforeRequest);
            const point = view.state.doc.line(line).to;
            view.dispatch({selection: {anchor: point}});
            const snapshot = view.state.doc;
            const pending = serverCompletionSource(new CompletionContext(view.state, point, explicit, view));
            assert.ok(pending, name);
            const request = await requested;
            const inFlight = prepend(beforeReply);
            reply(request.id, result);
            let completion = await pending;
            assert.equal(completion.options.length, 1, name);
            let {from, to} = completion;
            const requestRange = [bytes(snapshot, from), bytes(snapshot, to)];
            // Match autocomplete's mapping of an active result through non-typing edits.
            function map(changes) {
                if (!changes) return;
                from = changes.mapPos(from, -1);
                to = changes.mapPos(to, 1);
                completion = completion.map?.(completion, changes) ?? completion;
            }
            map(inFlight);
            const responseRange = [bytes(view.state.doc, from), bytes(view.state.doc, to)];
            map(prepend(beforeApply));
            assert.deepEqual(wire.map(m => m.method), beforeRequest
                ? ['textDocument/didOpen', 'textDocument/didChange'] : ['textDocument/didOpen']);
            const [option] = completion.options;
            if (typeof option.apply === 'function') option.apply(view, option, from, to);
            else view.dispatch(insertCompletionText(view.state, option.apply ?? option.label, from, to));
            console.log(JSON.stringify({...step, caret: bytes(snapshot, point), method: request.method,
                params: request.params, wire, requestRange, responseRange, accepted: view.state.doc.toString()}));
        } finally {
            plugin.destroy();
            await Promise.resolve();
            client.disconnect();
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
