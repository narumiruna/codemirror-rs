// node crates/lsp-client/tests/fixtures/lsp_initialize_params.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-initialize-params-'));
try {
    const {load, pins} = pinnedModules(process.argv[2], scratch, {offline: true});
    const name = '@codemirror/lsp-client';
    const {version, integrity} = pins.get(name);
    const {LSPClient, serverDiagnostics} = await load(name);
    assert.equal(version, '6.3.1');
    console.log(JSON.stringify({pin: [name, version, integrity]}));
    const first = {
        textDocument: {hover: {contentFormat: ['plaintext']}, completion: {completionItem: {snippetSupport: false}}},
        experimental: {list: ['a','b'], depth: {enabled: true, format: 'short'}, flag: 'old'},
    };
    const second = {
        textDocument: {hover: null},
        experimental: {list: {0: null, 2: 'c'}, depth: {enabled: null, format: 'long'}, flag: false, newlyNull: null},
    };
    const third = {
        experimental: {list: ['x'], depth: 'scalar', flag: {mode: 'ready'}},
        textDocument: {completion: {completionItem: {snippetSupport: true}}},
    };
    const cases = [
        ['defaults', undefined, undefined, []],
        ['empty root, explicit null options', '', null, [null]],
        ['one extension', 'file:///memory/project', {tabs: false, nested: ['🐱', {}]}, [first]],
        ['stock diagnostics and recursive overrides', 'file:///memory/project', {}, [serverDiagnostics().clientCapabilities, first, second]],
        ['three extensions', undefined, 0, [first, second, third]],
    ];
    for (const [label, rootUri, initializationOptions, capabilities] of cases) {
        const wire = [];
        let receive;
        const client = new LSPClient({rootUri, initializationOptions,
            extensions: capabilities.map(clientCapabilities => ({clientCapabilities})),
        }).connect({
            subscribe(callback) { receive = callback; },
            unsubscribe(callback) { assert.equal(receive, callback); },
            send(raw) { wire.push(JSON.parse(raw)); },
        });
        try {
            receive(JSON.stringify({jsonrpc: '2.0', id: wire[0].id, result: {capabilities: {}}}));
            await client.initializing;
            assert.deepEqual(wire[1], {jsonrpc: '2.0', method: 'initialized', params: {}});
            console.log(JSON.stringify({label, rootUri, initializationOptions, capabilities, wire}));
        } finally {
            client.disconnect();
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
