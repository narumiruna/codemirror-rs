// Passive stdio replay of utf16_signature.mjs output from @codemirror/lsp-client 6.3.1.
// This peer imports no server or browser code and makes no network requests.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const [pin, scenario, ...rows] = readFileSync(new URL('./utf16_signature.jsonl', import.meta.url), 'utf8')
    .trim().split('\n').map(line => JSON.parse(line));
const row = name => rows.find(row => row.name === name);
const {method: signature, paramsJSON: invoked} = row('invoke inside pair').sent;
const seed = row('tuple inside pair and raw docs').resultJSON;
// Add explicit nulls, unknown fields, whitespace, and a different escape spelling.
// A retrigger must send these bytes as received, not as reserialized display data.
const extended = seed.slice(0, -1) + String.raw`, "activeSignature":null, "extension":{"isolated":"\uDC00","unset":null}}`;
const retrigger = row('selection debounce from second stored line').sent.paramsJSON
    .replace('"triggerKind":3,"isRetrigger":true,', String.raw`"triggerKind":2,"isRetrigger":true,"triggerCharacter":"\udc00",`)
    .replace(seed, () => extended);
const malformed = String.raw`{"signatures":[{"label":false}],"extra":"\ud800"}`;
const open = 'textDocument/didOpen', close = 'textDocument/didClose';
const expected = [['initialize', 1], ['initialized'], [open], ...Array.from({length: 6}, () => ['test/padding']),
    [signature, 4], [signature, 5], ['$/cancelRequest'], ...[6, 7, 8, 9, 10, 11].map(id => [signature, id]),
    [close], [open], [signature, 12], ['shutdown', 13], ['exit']];
const send = body => process.stdout.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
const result = (id, raw) => send(`{"jsonrpc":"2.0","id":${JSON.stringify(id)},"result":${raw}}`);
const notice = name => send(`{"jsonrpc":"2.0","method":"test/${name}"}`);
const utf8 = new TextDecoder('utf-8', {fatal: true});
let pending = Buffer.alloc(0), version = 0, padding = 0;
for await (const chunk of process.stdin) {
    pending = Buffer.concat([pending, chunk]);
    for (;;) {
        const end = pending.indexOf('\r\n\r\n');
        if (end < 0) break;
        const header = /^Content-Length: ([1-9]\d*)$/.exec(utf8.decode(pending.subarray(0, end)));
        assert.ok(header);
        const from = end + 4, to = from + Number(header[1]);
        if (pending.length < to) break;
        const body = utf8.decode(pending.subarray(from, to));
        pending = pending.subarray(to);
        const {jsonrpc, id, method, params} = JSON.parse(body);
        assert.equal(jsonrpc, '2.0');
        assert.deepEqual(id === undefined ? [method] : [method, id], expected.shift());
        if (method === open) {
            assert.deepEqual(params.textDocument, {uri: pin.uri, languageId: 'plaintext', version: version++,
                text: scenario.lines.map(line => String.fromCharCode(...line)).join('\n')});
        }
        if (method === close) assert.deepEqual(params, {textDocument: {uri: pin.uri}});
        if (method === 'test/padding' && ++padding === 6) notice('ready');
        if (method === '$/cancelRequest') {
            assert.deepEqual(params, {id: 4});
            result(4, extended);
        }
        if (method === signature) {
            if (id === 5) assert.deepEqual(params, JSON.parse(invoked));
            else assert.equal(body, `{"jsonrpc":"2.0","id":${id},"method":"${method}","params":${id === 6 ? retrigger : invoked}}`);
        }
        switch (id) {
        case 1: result(id, '{"capabilities":{"signatureHelpProvider":{}}}'); break;
        case 5: result('4', malformed); result(id, extended); result(id, '{"signatures":[]}'); break;
        case 6: case 12: case 13: result(id, 'null'); break;
        case 7: case 8: case 11: result(id, malformed); break;
        case 9: notice('held'); break;
        case 10:
            result(9, String.raw`{"signatures":[{"label":"\u00zz"}]}`);
            result(9, malformed);
            send(`{"jsonrpc":"2.0","id":${id},"error":{"code":-32800,"message":"cancelled"}}`);
            break;
        }
    }
}
assert.equal(pending.length, 0);
assert.deepEqual(expected, []); // Also rejects automatic sync, cancellation, and host commands.
