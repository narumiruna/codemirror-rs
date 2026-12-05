// Headless fake-peer capture. Run with the local npm archive directory as the only argument.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node lsp_incremental_reconnect.mjs ARCHIVES');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-incremental-reconnect-'));
try {
    const {load, pins, installed} = pinnedModules(process.argv[2], scratch);
    const name = '@codemirror/lsp-client';
    assert.equal(pins.get(name).version, '6.3.1');
    assert.equal(pins.get(name).integrity,
        'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==');

    // The shared loader can download missing archives. Allow only the local
    // extractors on PATH so a missing archive fails without invoking curl.
    const bin = join(scratch, 'bin');
    mkdirSync(bin);
    for (const tool of ['tar', 'gzip']) symlinkSync(`/usr/bin/${tool}`, join(bin, tool));
    const path = process.env.PATH;
    process.env.PATH = bin;
    let LSPClient, LSPPlugin, EditorState;
    try {
        ({LSPClient, LSPPlugin} = await load(name));
        ({EditorState} = await load('@codemirror/state'));
    } finally {
        if (path === undefined) delete process.env.PATH;
        else process.env.PATH = path;
    }

    const uri = 'file:///memory/reconnect.txt';
    const rows = [{uri, pins: [...installed.keys()].sort().map(key => {
        const {version, integrity} = pins.get(key);
        return [key, version, integrity];
    })}];
    for (const [name, units, modes] of [
        ['incremental-reconnect', 1024, [2, 2]],
        ['below-threshold', 1023, [2, 2]],
        ['full-to-incremental', 1024, [1, 2]],
        ['incremental-to-full', 1024, [2, 1]],
        ['cold-start', 1024, [2]],
    ]) {
        const doc = '😀' + 'x'.repeat(units - 2);
        const client = new LSPClient();
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const view = {
            state: EditorState.create({doc}),
            plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
        };
        const lsp = new LSPPlugin(view, spec.value.arg);
        function edit(from, insert) {
            const tr = view.state.update({changes: {from, to: from + 1, insert}});
            view.state = tr.state;
            lsp.update({docChanged: tr.docChanged, changes: tr.changes});
            client.sync();
        }

        const handshakes = [];
        let peer;
        for (const [i, mode] of modes.entries()) {
            if (peer) {
                client.disconnect();
                assert.equal(peer.listener, undefined);
            }
            peer = fakePeer();
            client.connect(peer);
            const edited = i === modes.length - 1;
            if (edited) edit(2, 'Y');
            await Promise.resolve();
            assert.deepEqual(peer.wire.map(msg => msg.method), ['initialize']);
            const paused = peer.wire.splice(0);
            const version = client.workspace.getFile(uri).version;
            assert.equal(version, edited ? 1 : 0);
            const reply = {jsonrpc: '2.0', id: paused[0].id, result: {capabilities: {textDocumentSync: mode}}};
            peer.listener(JSON.stringify(reply));
            await client.initializing;
            const ready = peer.wire.splice(0);
            const methods = ['initialized', 'textDocument/didOpen'];
            if (edited) methods.push('textDocument/didChange');
            assert.deepEqual(ready.map(msg => msg.method), methods);
            assert.equal(ready[1].params.textDocument.version, 0);
            assert.equal(ready[1].params.textDocument.text, doc);
            handshakes.push({paused, version, reply, ready});
        }
        edit(3, 'Z');
        await Promise.resolve();
        const postReady = peer.wire.splice(0);
        assert.deepEqual(postReady.map(msg => msg.method), ['textDocument/didChange']);
        assert.equal(postReady[0].params.textDocument.version, 2);
        lsp.destroy();
        await Promise.resolve();
        const close = peer.wire.splice(0);
        assert.deepEqual(close.map(msg => msg.method), ['textDocument/didClose']);
        assert.equal(client.workspace.getFile(uri), null);
        client.disconnect();
        assert.equal(peer.listener, undefined);
        rows.push({name, units, handshakes, postReady, close});
    }
    for (const row of rows) console.log(JSON.stringify(row));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

function fakePeer() {
    return {
        wire: [],
        listener: undefined,
        send(raw) { this.wire.push(JSON.parse(raw)); },
        subscribe(fn) { this.listener = fn; },
        unsubscribe(fn) {
            if (this.listener === fn) this.listener = undefined;
        },
    };
}
