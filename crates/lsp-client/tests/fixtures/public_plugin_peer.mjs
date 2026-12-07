// Fixed local peer for the public cancelRequest(params) browser trace.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const row = readFileSync(new URL('public_plugin.jsonl', import.meta.url), 'utf8').trim().split('\n').map(JSON.parse).find(r => r.name === 'cancel');
const ids = [], seen = [];
function reply(id, result) {
    const body = JSON.stringify({jsonrpc:'2.0', id, result});
    process.stdout.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
}
function receive({id, method, params}) {
    if (method === 'initialize') return reply(id, {capabilities:{}});
    if (method === 'initialized') return;
    if (method === 'test/local') { assert.deepEqual(params, {v:1}); ids.push(id); return; }
    if (method === '$/cancelRequest') {
        const i = ids.indexOf(params.id);
        assert.equal(i, row.targets[seen.length]); seen.push(i);
        if (seen.length === 3) reply(ids[0], row.results[0]);
        if (seen.length === 4) { reply(ids[2], row.results[2]); reply(ids[1], row.results[1]); }
        return;
    }
    if (method === 'shutdown') { assert.deepEqual(seen, row.targets); return reply(id, null); }
    assert.equal(method, 'exit');
}
let buf = Buffer.alloc(0);
for await (const chunk of process.stdin) {
    buf = Buffer.concat([buf, chunk]);
    assert.ok(buf.length <= 65536);
    for (;;) {
        const at = buf.indexOf('\r\n\r\n'); if (at < 0) break;
        const [, n] = /^Content-Length: (\d+)$/.exec(buf.subarray(0, at).toString());
        const end = at + 4 + Number(n); if (end > buf.length) break;
        receive(JSON.parse(buf.subarray(at + 4, end))); buf = buf.subarray(end);
    }
}
