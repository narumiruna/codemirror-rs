// node utf16_workspace.mjs LOCAL_NPM_ARCHIVES > utf16_workspace.jsonl
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const root = mkdtempSync(join(tmpdir(), 'lsp-utf16-workspace-'));
try {
    const {load, pins} = pinnedModules(process.argv[2], root);
    const name = '@codemirror/lsp-client';
    assert.equal(pins.get(name).version, '6.3.1');
    assert.equal(pins.get(name).integrity,
        'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==');
    // The loader verifies each archive against its SHA512 pin. Do not let it
    // fetch missing archives; allow only the local extractors on PATH.
    const bin = join(root, 'bin');
    mkdirSync(bin);
    for (const tool of ['tar', 'gzip']) symlinkSync(`/usr/bin/${tool}`, join(bin, tool));
    process.env.PATH = bin;
    const {LSPClient, LSPPlugin, formatDocument} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const client = new LSPClient();
    const wire = [];
    let receive, formatReply;
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    await client.connect({
        subscribe(fn) { receive = fn; },
        unsubscribe() { receive = undefined; },
        send(raw) {
            const msg = JSON.parse(raw);
            if (msg.method === 'initialize') {
                queueMicrotask(() => reply(msg.id, {capabilities: {textDocumentSync: 2, documentFormattingProvider: true}}));
            } else if (msg.method === 'textDocument/formatting') {
                formatReply = msg.id;
            } else if (msg.method !== 'initialized') {
                assert.equal(msg.jsonrpc, '2.0');
                wire.push(raw);
            }
        },
    }).initializing;

    function open(uri, lines, languageId = 'plaintext') {
        const [spec] = client.plugin(uri, languageId)[0];
        const view = {
            state: EditorState.create({doc: Text.of(lines), extensions: EditorState.lineSeparator.of('||')}),
            plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                lsp.update({docChanged: tr.docChanged, changes: tr.changes});
            },
        };
        const lsp = new LSPPlugin(view, spec.value.arg);
        return {view, close: () => lsp.destroy(), edit: changes => view.dispatch({changes})};
    }

    async function capture(step) {
        await Promise.resolve();
        const files = client.workspace.files.map(({uri, version, doc, view}) =>
            [uri, version, doc.toJSON().map(pack), view.state.doc.toJSON().map(pack)]);
        console.log(JSON.stringify({step, wire: wire.splice(0), files}));
    }

    const aUri = 'file:///memory/a.txt', bUri = 'file:///memory/b.txt';
    const aLines = ['a😀\ud800\r\n', 'b' + 'x'.repeat(1015)];
    const a = open(aUri, aLines), b = open(bUri, ['z\udc00']);
    await capture('open');
    b.view.dispatch({selection: {anchor: 1}});
    client.sync();
    await capture('idle');

    let settled;
    const withMapping = client.withMapping.bind(client);
    client.withMapping = fn => settled = withMapping(fn);
    assert(formatDocument(b.view));
    await Promise.resolve();
    assert.notEqual(formatReply, undefined);
    reply(formatReply, [{range: {start: {line: 0, character: 1}, end: {line: 0, character: 2}}, newText: '\ud800||z'}]);
    await settled;
    a.edit({from: 2, to: 3, insert: 'Q||'});
    a.edit({from: 8, to: 9, insert: '\udc00'});
    await capture('queued');
    client.sync();
    await capture('incremental-and-full');

    a.edit({from: 0, insert: '!'});
    a.edit({from: 0, to: 1});
    client.sync();
    await capture('cancelled');
    a.edit({from: 1023, to: 1024});
    b.edit({from: 0, to: 1, insert: 'z'});
    client.sync();
    await capture('below-cutoff-and-equal-replacement');

    a.edit({from: 0, insert: '?'});
    a.close();
    const reopened = open(aUri, aLines);
    await capture('reopen');
    client.sync();
    await capture('idle-after-reopen');
    reopened.close();
    b.close();
    await capture('close');

    const controls = String.fromCharCode(...Array.from({length: 32}, (_, i) => i));
    const c = open('file:///memory/é"\\\t.txt', [controls + '"\\\u2028\u2029\u{10ffff}\ud800', '\udc00'], 'x-é"\\\0');
    await capture('escaping-open');
    c.close();
    await capture('escaping-close');
    client.disconnect();
    assert.equal(receive, undefined);
} finally {
    rmSync(root, {recursive: true, force: true});
}

// Compact, reversible representation: [prefix units, number of trailing x's].
function pack(text) {
    let prefix = text.length;
    while (prefix && text.charCodeAt(prefix - 1) === 120) prefix--;
    return [Array.from({length: prefix}, (_, i) => text.charCodeAt(i)), text.length - prefix];
}
