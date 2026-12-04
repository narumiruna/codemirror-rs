// Passive stdio peer for the SHA-512-pinned utf16_hover.mjs capture.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const [pin, row] = readFileSync(new URL('./utf16_hover.jsonl', import.meta.url), 'utf8')
    .trim().split('\n').map(line => JSON.parse(line));
const hover = row.request.method;
const malformed = String.raw`{"contents":[{"kind":"plaintext","value":"\udc00"},false]}`;
const expected = [['initialize', 1], ['initialized'], ['textDocument/didOpen'],
    [hover, 2], ['test/scalar', 3], ['$/cancelRequest'],
    ...[4, 5, 6, 7].map(id => [hover, id]), ['shutdown', 8], ['exit']];
function result(id, raw) {
    const body = `{"jsonrpc":"2.0","id":${JSON.stringify(id)},"result":${raw}}`;
    process.stdout.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
}
const utf8 = new TextDecoder('utf-8', {fatal: true});
let pending = Buffer.alloc(0);
for await (const chunk of process.stdin) {
    pending = Buffer.concat([pending, chunk]);
    for (;;) {
        const end = pending.indexOf('\r\n\r\n');
        if (end < 0) break;
        const header = /^Content-Length: ([1-9]\d*)$/.exec(utf8.decode(pending.subarray(0, end)));
        assert.ok(header);
        const from = end + 4, to = from + Number(header[1]);
        if (pending.length < to) break;
        const {jsonrpc, id, method, params} = JSON.parse(utf8.decode(pending.subarray(from, to)));
        pending = pending.subarray(to);
        assert.equal(jsonrpc, '2.0');
        assert.deepEqual(id === undefined ? [method] : [method, id], expected.shift());
        if (method === 'textDocument/didOpen') {
            assert.deepEqual(params.textDocument, {uri: pin.uri, languageId: 'plaintext', version: 0,
                text: pin.lines.map(line => String.fromCharCode(...line)).join('\n')});
        } else if (method === hover) {
            assert.deepEqual(params, row.request.params);
        } else if (method === '$/cancelRequest') {
            assert.deepEqual(params, {id: 2});
            result('2', malformed);
            result(2, row.replyJSON);
        }
        switch (id) {
        case 1: result(id, '{"capabilities":{"hoverProvider":true}}'); break;
        case 3: result(id, '17'); break;
        case 4: case 5: result(id, malformed); break;
        case 6: case 8: result(id, 'null'); break;
        case 7: result(id, row.replyJSON); result(id, 'null'); break;
        }
    }
}
assert.equal(pending.length, 0);
assert.deepEqual(expected, []);
