// Passive peer: check client frames and replay pinned result JSON without a server.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const rows = file => readFileSync(new URL(file, import.meta.url), 'utf8').trim().split('\n').map(line => JSON.parse(line));
const [pin, raw, ...completion] = rows('./utf16_completion.jsonl');
const empty = completion.find(row => row.name === 'null reply');
const [, presentation] = rows('./utf16_completion_presentation.jsonl');
const sideEdit = JSON.parse(completion.find(row => row.name === 'linked snippet pick after indent reconfiguration').replyJSON).items[1];
const format = rows('./lsp_pinned_formatting.jsonl').find(row => row.name === 'split-pair reply and custom breaks');
const methods = ['initialize', 'initialized', 'textDocument/didOpen', raw.method,
    'textDocument/formatting', raw.method, '$/cancelRequest', ...Array(5).fill(raw.method),
    'textDocument/didClose', 'textDocument/didOpen', 'shutdown', 'exit'];
let nextId = 1;
const send = body => process.stdout.write(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n${body}`);
const result = (id, json) => send(`{"jsonrpc":"2.0","id":${JSON.stringify(id)},"result":${json}}`);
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
        const body = utf8.decode(pending.subarray(from, to));
        pending = pending.subarray(to);
        const {jsonrpc, id, method, params} = JSON.parse(body);
        assert.equal(jsonrpc, '2.0');
        assert.equal(method, methods.shift());
        if (id !== undefined) assert.equal(id, nextId++);
        if (method === 'textDocument/didOpen') {
            assert.deepEqual(params.textDocument, {uri: pin.uri, languageId: 'plaintext',
                version: nextId === 2 ? 0 : 1, text: raw.lines.map(line => String.fromCharCode(...line)).join('\n')});
        }
        if (method === '$/cancelRequest') {
            assert.deepEqual(params, {id: 2});
            result(2, raw.replyJSON);
        }
        if (method === raw.method) {
            const expected = id === 2 ? raw : empty;
            assert.deepEqual(params, JSON.parse(expected.paramsJSON));
            if (id !== 4) assert.equal(body, `{"jsonrpc":"2.0","id":${id},"method":"${method}","params":${expected.paramsJSON}}`);
        }
        switch (id) {
        case 1: result(id, '{"capabilities":{"textDocumentSync":2,"documentFormattingProvider":true,"completionProvider":{}}}'); break;
        case 3: assert.deepEqual(params, {...format.params, textDocument: {uri: pin.uri}}); result(id, format.replyJSON); break;
        case 4: result('2', raw.replyJSON); result(id, '[]'); break;
        case 5: case 9: result(id, empty.replyJSON); break;
        case 6: result(id, '[{"label":null}]'); break;
        case 7: send('{"jsonrpc":"2.0","method":"test/held"}'); break;
        case 8: result(7, raw.replyJSON); result(id, `[${presentation.itemJSON},${JSON.stringify(sideEdit)}]`); break;
        case 10: result(id, 'null'); break;
        }
    }
}
assert.equal(pending.length, 0);
assert.deepEqual(methods, []); // Also rejects auto-applied changes or commands.
assert.equal(nextId, 11);
