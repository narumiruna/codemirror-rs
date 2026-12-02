// node crates/lsp-client/tests/fixtures/lsp_sync_text_lines.mjs <populated-archive-root>
// Use the local SHA-512 pins. For offline replay, expose tar and gzip but not curl on PATH.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-sync-text-lines-')));
try {
    const name = '@codemirror/lsp-client';
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const pin = pins.get(name);
    const uri = 'file:///memory/sync.txt';
    const capabilities = {textDocumentSync: 2};
    const lines = ['a😀\r', 'é\rQ\r\n字😀b', 'x'.repeat(1010)];
    const wire = [];
    let receive;
    const client = new LSPClient();
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({
            jsonrpc: '2.0', id: message.id, result: {capabilities}
        })));
        if (message.method.startsWith('textDocument/')) wire.push(message);
    }}).initializing;

    // Use the real attachment and sync code, without a DOM or language server.
    const [spec] = client.plugin(uri, 'plaintext')[0];
    const view = {
        state: EditorState.create({doc: Text.of(lines)}),
        plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
    };
    const lsp = new LSPPlugin(view, spec.value.arg);
    try {
        await Promise.resolve();
        assert.deepEqual(wire.map(m => m.method), ['textDocument/didOpen']);
        console.log(JSON.stringify({package: `${name}@${pin.version}`, integrity: pin.integrity,
            uri, capabilities, lines, didOpen: wire.pop()}));

        async function step(name, edits, expectedUnits, incremental) {
            const startState = view.state;
            const bytes = pos => Buffer.byteLength(startState.doc.sliceString(0, pos));
            const changes = edits.map(({from, to, lines}) => ({from: bytes(from), to: bytes(to), lines}));
            const tr = startState.update({changes: edits.map(({from, to, lines}) => ({from, to, insert: Text.of(lines)}))});
            view.state = tr.state;
            lsp.update({docChanged: tr.docChanged, changes: tr.changes});
            client.sync();
            client.sync(); // No second notification when there are no pending edits.
            await Promise.resolve();
            assert.deepEqual(wire.map(m => m.method), ['textDocument/didChange']);
            const didChange = wire.pop();
            assert.equal(view.state.doc.length, expectedUnits);
            assert.ok(didChange.params.contentChanges.every(event => ('range' in event) === incremental));
            console.log(JSON.stringify({name, changes, units: view.state.doc.length,
                syncedLines: view.state.doc.toJSON(), didChange}));
        }

        const doc = view.state.doc;
        assert.equal(doc.length, 1025);
        await step('right-to-left', [
            {from: 0, to: 1, lines: ['界😀']},
            // This position splits flat CRLF but is the end of a stored line.
            {from: doc.line(1).to, to: doc.line(1).to, lines: ['', '']},
            {from: doc.line(2).to - 1, to: doc.line(2).to, lines: ['猫\r\n😀']},
        ], 1032, true);
        await step('at-limit', [{from: 1024, to: view.state.doc.length, lines: ['']}], 1024, true);
        await step('below-limit', [{from: 1023, to: view.state.doc.length, lines: ['']}], 1023, false);
    } finally {
        lsp.destroy();
        await Promise.resolve();
        client.disconnect();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
