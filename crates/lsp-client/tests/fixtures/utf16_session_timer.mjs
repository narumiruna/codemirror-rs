// Capture the initialization gate and request timer on the verified upstream client.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'lsp-session-timer-'));
const {setTimeout, clearTimeout} = globalThis;
try {
    const {load, pins} = pinnedModules(process.argv[2], root, {offline: true});
    const name = '@codemirror/lsp-client';
    const {LSPClient} = await load(name);
    let now = 0, serial = 0, receive;
    const scheduled = new Map(), sent = [];
    globalThis.setTimeout = (run, delay) => {
        scheduled.set(++serial, {at: now + delay, run});
        return serial;
    };
    globalThis.clearTimeout = id => scheduled.delete(id);
    const advance = time => {
        now = time;
        for (const [id, timer] of scheduled) if (timer.at <= now) {
            scheduled.delete(id);
            timer.run();
        }
    };
    const client = new LSPClient().connect({
        subscribe(fn) { receive = fn; }, unsubscribe() {},
        send(raw) {
            const {method, id} = JSON.parse(raw);
            sent.push([now, method, id ?? null]);
        },
    });
    client.notification('custom/notice', {label: '\ud800'});
    const request = client.request('textDocument/references', {
        textDocument: {uri: 'memory:a'}, position: {line: 0, character: 1}, context: {includeDeclaration: true},
    }).then(() => assert.fail('unexpected reply'), err => err.message);
    const handshakeDeadline = scheduled.values().next().value.at;
    advance(handshakeDeadline - 1);
    receive(JSON.stringify({jsonrpc: '2.0', id: 1, result: {capabilities: {referencesProvider: true}}}));
    await client.initializing;
    await Promise.resolve();
    const requestDeadline = scheduled.values().next().value.at;
    advance(requestDeadline);
    assert.equal(await request, 'Request timed out');
    assert.equal(scheduled.size, 0);
    const {version, integrity} = pins.get(name);
    console.log(JSON.stringify({version, integrity, handshakeDeadline, requestDeadline, sent}));
} finally {
    Object.assign(globalThis, {setTimeout, clearTimeout});
    rmSync(root, {recursive: true, force: true});
}
