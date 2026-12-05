// Passive peer: replay literal JSON frame bodies supplied by the test.
import assert from 'node:assert/strict';

const frame = body => `Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`;
const send = body => process.stdout.write(frame(body));
const bodies = process.argv.slice(2);
const utf8 = new TextDecoder('utf-8', {fatal: true});
const expected = [
    {jsonrpc: '2.0', id: 1, method: 'initialize', params: {}},
    {jsonrpc: '2.0', method: 'initialized', params: {}},
    {jsonrpc: '2.0', id: 2, method: 'shutdown'},
    {jsonrpc: '2.0', method: 'exit'},
];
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
        const message = JSON.parse(utf8.decode(pending.subarray(from, to)));
        pending = pending.subarray(to);
        assert.deepEqual(message, expected.shift()); // No automatic requests or edits.
        switch (message.method) {
        case 'initialize': send('{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}'); break;
        case 'initialized': process.stdout.write(bodies.map(frame).join('')); break;
        case 'shutdown': send('{"jsonrpc":"2.0","id":2,"result":null}'); break;
        }
    }
}
assert.equal(pending.length, 0);
assert.deepEqual(expected, []);
