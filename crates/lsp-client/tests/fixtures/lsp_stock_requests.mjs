// node crates/lsp-client/tests/fixtures/lsp_stock_requests.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply the local archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-stock-requests-'));
try {
    const {load, pins} = pinnedModules(process.argv[2], scratch);
    const name = '@codemirror/lsp-client';
    const {version, integrity} = pins.get(name);
    assert.equal(version, '6.3.1');
    const bin = join(scratch, 'bin');
    mkdirSync(bin);
    for (const tool of ['tar', 'gzip']) symlinkSync(`/usr/bin/${tool}`, join(bin, tool));
    const path = process.env.PATH;
    process.env.PATH = bin;
    let LSPClient;
    try {
        ({LSPClient} = await load(name));
    } finally {
        if (path === undefined) delete process.env.PATH;
        else process.env.PATH = path;
    }
    const wire = [], notices = [];
    let receive;
    const client = new LSPClient({unhandledNotification(_client, method, params) {
        notices.push({jsonrpc: '2.0', method, params});
    }}).connect({
        subscribe(callback) { receive = callback; },
        unsubscribe(callback) { assert.equal(callback, receive); },
        send(raw) { wire.push(JSON.parse(raw)); },
    });
    const incoming = data => {
        const message = {jsonrpc: '2.0', ...data};
        receive(JSON.stringify(message));
        return message;
    };
    const ask = (id, method) => incoming({id, method, params: {items: []}});
    try {
        const initId = wire[0].id;
        const initRequests = [ask(initId, 'workspace/configuration'),
            ask(String(initId), 'workspace/configuration')];
        const initResult = incoming({id: initId, result: {capabilities: {hoverProvider: true}}});
        await client.initializing;
        const pending = client.request('textDocument/hover', {textDocument: {uri: 'file:///memory/main.txt'}, position: {line: 0, character: 0}});
        await Promise.resolve();
        const query = wire.at(-1);
        assert.equal(query.method, 'textDocument/hover');
        const readyRequests = [ask(query.id, 'workspace/configuration'),
            ask(String(query.id), 'workspace/applyEdit')];
        incoming({method: 'test/notice', params: {phase: 'ready'}});
        const queryResult = incoming({id: query.id, result: {contents: 'example'}});
        assert.deepEqual(await pending, queryResult.result);
        console.log(JSON.stringify({pin: [name, version, integrity], initRequests, initResult,
            readyRequests, notices, query, queryResult, wire}));
    } finally {
        client.disconnect();
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
