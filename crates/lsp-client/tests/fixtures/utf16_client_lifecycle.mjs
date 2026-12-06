// node utf16_client_lifecycle.mjs LOCAL_NPM_ARCHIVES > utf16_client_lifecycle.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-client-'));
try {
    const {load, pins, installed} = pinnedModules(process.argv[2], scratch, {offline: true});
    const name = '@codemirror/lsp-client';
    assert.equal(pins.get(name).version, '6.3.1');
    assert.equal(pins.get(name).integrity,
        'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==');
    const {LSPClient, LSPPlugin} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const aUri = 'file:///memory/a.txt', bUri = 'file:///memory/b.txt';
    const client = new LSPClient();
    let peer;
    const wire = [];
    console.log(JSON.stringify({pins: [...installed.keys()].sort().map(key => {
        const {version, integrity} = pins.get(key);
        return [key, version, integrity];
    })}));

    function open(uri, languageId, lines) {
        const [spec] = client.plugin(uri, languageId)[0];
        const view = {
            state: EditorState.create({doc: Text.of(lines)}),
            plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
        };
        const lsp = new LSPPlugin(view, spec.value.arg);
        return {
            edit(changes) {
                const tr = view.state.update({changes});
                view.state = tr.state;
                lsp.update({docChanged: tr.docChanged, changes: tr.changes});
            },
            close() { lsp.destroy(); },
        };
    }

    function connect() {
        peer = {
            control: [],
            send(raw) {
                const msg = JSON.parse(raw);
                if (msg.method.startsWith('textDocument/')) {
                    assert.deepEqual(this.control.map(msg => msg.method), ['initialize', 'initialized']);
                    wire.push(raw);
                } else {
                    this.control.push(msg);
                }
            },
            subscribe(fn) { this.receive = fn; },
            unsubscribe(fn) { if (this.receive === fn) this.receive = undefined; },
        };
        client.connect(peer);
    }

    async function ready(sync) {
        assert.deepEqual(peer.control.map(msg => msg.method), ['initialize']);
        peer.receive(JSON.stringify({jsonrpc: '2.0', id: peer.control[0].id,
            result: {capabilities: {textDocumentSync: sync}}}));
        await client.initializing;
    }

    async function capture(step) {
        await Promise.resolve();
        const files = client.workspace.files.map(({uri, version, doc, view}) =>
            [uri, version, doc.toJSON().map(pack), view.state.doc.toJSON().map(pack)]);
        console.log(JSON.stringify({step, wire: wire.splice(0), files}));
    }

    const a = open(aUri, 'fixture-a', ['😀\ud800\r\n', 'x'.repeat(1018)]);
    let b = open(bUri, 'fixture-b', ['z\udc00']);
    b.edit({from: 0, to: 1, insert: '|'});
    await capture('offline');
    connect();
    a.edit({from: 1, to: 2, insert: 'Q'});
    client.sync();
    await capture('cold-paused');
    b.close();
    b = open(bUri, 'fixture-new', ['\udc00']);
    b.edit({from: 0, insert: 'U'});
    client.sync();
    await capture('cold-paused-reopen');
    await ready({openClose: false, change: 2});
    client.sync();
    await capture('cold-ready');

    a.edit([{from: 4, to: 5, insert: '\udc00'}, {from: 7, to: 8, insert: 'Z'}]);
    client.sync();
    await capture('incremental');
    client.disconnect();
    assert.equal(peer.receive, undefined);

    connect();
    a.edit({from: 6, to: 7, insert: '\ud800'});
    client.sync();
    await capture('replacement-paused');
    await ready(1);
    client.sync();
    await capture('replacement-ready');
    a.edit({from: 7, to: 8, insert: 'T'});
    client.sync();
    await capture('full');
    client.disconnect();

    connect();
    await ready(0);
    client.sync();
    await capture('disabled-ready');
    a.edit({from: 0, to: 1});
    client.sync();
    await capture('disabled-change');
    b.close();
    a.close();
    await capture('disabled-close');
    client.disconnect();
} finally {
    rmSync(scratch, {recursive: true, force: true});
}

function pack(line) {
    // Keep padding compact; slice by UTF-16 units rather than code points.
    let length = line.length;
    while (length && line.charCodeAt(length - 1) === 120) length--;
    return [Array.from({length}, (_, i) => line.charCodeAt(i)), line.length - length];
}
