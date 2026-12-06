// Passive stdio peer. Replay original window and custom notification payloads.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const rows = readFileSync(new URL('./utf16_window_notifications.jsonl', import.meta.url), 'utf8')
    .trim().split('\n').map(line => JSON.parse(line));
const show = rows.find(row => row.name === 'error is literal in first view');
const log = rows.find(row => row.name === 'warning log');
const routing = readFileSync(new URL('./utf16_notification_routing.jsonl', import.meta.url), 'utf8')
    .trim().split('\n').map(line => JSON.parse(line));
const expected = ['initialize', 'initialized', 'shutdown', 'exit'];
const send = message => {
    const body = `{"jsonrpc":"2.0",${message}}`;
    process.stdout.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
};
const notify = ({method, paramsJSON}) =>
    send(`"method":${JSON.stringify(method)},"params":${paramsJSON}`);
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
        const {jsonrpc, method, id} = JSON.parse(utf8.decode(pending.subarray(from, to)));
        pending = pending.subarray(to);
        assert.equal(jsonrpc, '2.0');
        assert.equal(method, expected.shift());
        if (method === 'initialize') send(`"id":${id},"result":{"capabilities":{}}`);
        if (method === 'initialized') {
            notify(show);
            notify(log);
            send('"id":9,"method":"window/showMessage","params":{"type":3,"message":"request"}');
            notify({method: 'example/notice', paramsJSON: '{}'});
            for (const step of ['custom array', 'unknown method']) {
                const {wire} = routing.find(row => row.step === step);
                send(wire.slice('{"jsonrpc":"2.0",'.length, -1));
            }
            notify({method: 'window/logMessage', paramsJSON: '[]'});
            notify(log); // The scalar poll still rejects the isolated unit.
            notify({method: 'window/logMessage', paramsJSON: '{"type":2,"message":"scalar"}'});
        }
        if (method === 'shutdown') send(`"id":${id},"result":null`);
    }
}
assert.equal(pending.length, 0);
assert.deepEqual(expected, []);
