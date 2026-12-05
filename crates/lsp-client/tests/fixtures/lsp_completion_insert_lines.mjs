// node crates/lsp-client/tests/fixtures/lsp_completion_insert_lines.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-completion-insert-lines-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, serverCompletionSource} = await load('@codemirror/lsp-client');
    const {EditorState, StateEffect, Text} = await load('@codemirror/state');
    const {CompletionContext, insertCompletionText} = await load('@codemirror/autocomplete');
    const pin = pins.get('@codemirror/lsp-client');
    const uri = 'file:///memory/completion-insert.txt';
    const capabilities = {completionProvider: {}, textDocumentSync: 2};
    const lines = ['// a😀', '😀pr', 'tail'];
    const range = (line, from, to) => ({start: {line, character: from}, end: {line, character: to}});
    const primary = range(1, 2, 4);
    const side = range(0, 0, 3);
    const defaults = (...items) => ({isIncomplete: false, itemDefaults: {editRange: primary}, items});
    const bytes = (doc, pos) => Buffer.byteLength(doc.sliceString(0, pos));
    const extensions = separator => separator == null ? [] : EditorState.lineSeparator.of(separator);
    console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, capabilities}));

    for (const step of [
        {name: 'default-insert-text', separator: null, result: [{label: 'print', insertText: 'é\r😀\r\n猫\nend'}]},
        {name: 'empty-edit-text-falls-back-to-insert', separator: null,
            result: defaults({label: 'print', filterText: 'printer', textEditText: '', insertText: 'print()'})},
        {name: 'empty-edit-text-falls-back-to-label', separator: null,
            result: defaults({label: 'print', filterText: 'printer', textEditText: ''})},
        {name: 'lf-content-cr', separator: '\n', result: [{label: 'print',
            textEdit: {range: primary, newText: 'é\r\n😀'},
            additionalTextEdits: [{range: side, newText: '//\r\nβ\r '}]}]},
        {name: 'crlf-incremental', separator: '\r\n', pad: 1024,
            result: defaults({label: 'print', textEditText: 'é\nraw\r\n😀',
                additionalTextEdits: [{range: side, newText: '//\r\nβ\n '}]})},
        {name: 'reused-after-reconfigure', separator: '\n', reconfigure: '||',
            result: defaults({label: 'print', textEditText: 'print||猫\nraw',
                additionalTextEdits: [{range: side, newText: '//||β\r '},
                    {range: range(2, 0, 4), newText: 'skip||this'}]})},
    ]) {
        const {name, separator, result, reconfigure} = step;
        let receive, request;
        const wire = [];
        const reply = (id, result) => queueMicrotask(() => receive(JSON.stringify({jsonrpc: '2.0', id, result})));
        const client = new LSPClient();
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            switch (message.method) {
            case 'initialize': reply(message.id, {capabilities}); break;
            case 'initialized': case 'textDocument/didClose': break;
            case 'textDocument/didOpen': case 'textDocument/didChange': wire.push(message); break;
            case 'textDocument/completion': request = message; reply(message.id, result); break;
            default: assert.fail(`unexpected method: ${message.method}`);
            }
        }}).initializing;

        const input = step.pad ? [...lines, 'x'.repeat(step.pad)] : lines;
        const doc = Text.of(input);
        const point = doc.line(2).to;
        let lastTransaction;
        const view = {
            state: EditorState.create({doc, selection: {anchor: point}, extensions: extensions(separator)}),
            plugin: () => plugin,
            dispatch(...specs) {
                lastTransaction = this.state.update(...specs);
                this.state = lastTransaction.state;
                plugin.update(lastTransaction);
            },
        };
        const plugin = new LSPPlugin(view, {client, uri, languageID: 'plaintext'});
        try {
            let completion = await serverCompletionSource(new CompletionContext(view.state, point, true, view));
            let {from, to} = completion;
            const responseRange = [bytes(doc, from), bytes(doc, to)];
            let beforeApply;
            if (reconfigure != null) {
                // Keep the result after typing; change a side edit's range at the same time.
                const tail = doc.line(3);
                const edits = [{from: point, to: point, insert: 'i'}, {from: tail.from + 1, to: tail.from + 2, insert: 'E'}];
                beforeApply = edits.map(({from, to, insert}) => ({from: bytes(doc, from), to: bytes(doc, to), insert}));
                view.dispatch({changes: edits});
                const changes = lastTransaction.changes;
                from = changes.mapPos(from, -1);
                to = changes.mapPos(to, 1);
                completion = completion.map(completion, changes);
                assert.equal(completion.validFor.test(view.state.sliceDoc(from, to)), true, name);
                view.dispatch({effects: StateEffect.reconfigure.of(extensions(reconfigure))});
            }
            const [option] = completion.options;
            const before = view.state.doc;
            if (typeof option.apply === 'function') option.apply(view, option, from, to);
            else view.dispatch(insertCompletionText(view.state, option.apply ?? option.label, from, to));
            const changes = [];
            lastTransaction.changes.iterChanges((from, to, _fromB, _toB, insert) => {
                changes.push([bytes(before, from), bytes(before, to), insert.toJSON()]);
            });
            client.sync();
            await Promise.resolve();
            assert.deepEqual(wire.map(m => m.method), ['textDocument/didOpen', 'textDocument/didChange']);
            assert.equal('range' in wire[1].params.contentChanges[0], step.pad != null, name);
            console.log(JSON.stringify({name, separator, reconfigure, beforeApply, result, lines: input,
                caret: bytes(doc, point), method: request.method, params: request.params, responseRange,
                changes, accepted: view.state.doc.toJSON(), wire}));
        } finally {
            plugin.destroy();
            await Promise.resolve();
            client.disconnect();
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
