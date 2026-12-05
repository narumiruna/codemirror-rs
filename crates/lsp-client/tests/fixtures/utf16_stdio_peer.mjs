// Fake stdio peer for stdio_frames_match_pinned_peer_in_node.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const docs = readFileSync(new URL('./utf16_workspace.jsonl', import.meta.url), 'utf8')
    .trim().split('\n').flatMap(line => JSON.parse(line).wire);
const rename = JSON.parse(readFileSync(new URL('./lsp_utf16_rename.jsonl', import.meta.url), 'utf8').split('\n')[1]);
assert.equal(rename.case, 'exact');
const format = readFileSync(new URL('./lsp_pinned_formatting.jsonl', import.meta.url), 'utf8')
    .trim().split('\n').map(line => JSON.parse(line)).find(row => row.name === 'split-pair reply and custom breaks');
const renameResult = JSON.parse(rename.responseJSON);
const formatResult = JSON.parse(format.replyJSON);
const renameIds = [5, 6, 8, 9, 11, 12];
const formatIds = [13, 14, 15];
const stateIds = [2, 7, 10];
const expected = ['initialize', 'initialized', 'test/state', ...Array(6).fill('test/padding'),
    'textDocument/rename', 'textDocument/rename', '$/cancelRequest', 'test/state',
    'textDocument/rename', 'textDocument/rename', 'test/state', 'textDocument/rename',
    'textDocument/rename', ...Array(3).fill('textDocument/formatting'), ...docs, 'shutdown', 'exit'];
const utf8 = new TextDecoder('utf-8', {fatal: true, ignoreBOM: true});
const frame = body => Buffer.concat([Buffer.from(`Content-Length: ${Buffer.byteLength(body)}\r\n\r\n`), Buffer.from(body)]);
const sendBody = body => process.stdout.write(frame(body));
const send = fields => sendBody(JSON.stringify({jsonrpc: '2.0', ...fields}));

let held;

let pending = Buffer.alloc(0);
for await (const chunk of process.stdin) {
    pending = Buffer.concat([pending, chunk]);
    for (;;) {
        const end = pending.indexOf('\r\n\r\n');
        if (end < 0) break;
        const header = /^Content-Length: ([1-9]\d*)$/.exec(utf8.decode(pending.subarray(0, end)));
        assert.ok(header);
        const length = Number(header[1]), from = end + 4;
        if (pending.length < from + length) break;
        const json = utf8.decode(pending.subarray(from, from + length));
        const msg = JSON.parse(json);
        pending = pending.subarray(from + length);
        const want = expected.shift();
        assert.ok(want, 'unexpected extra frame');
        if (want.startsWith('{')) {
            assert.equal(length, Buffer.byteLength(want));
            assert.deepEqual(msg, JSON.parse(want)); // JS strings compare by UTF-16 unit.
            send({method: 'test/checked'});
            continue;
        }
        assert.equal(msg.jsonrpc, '2.0');
        assert.equal(msg.method, want);
        if (want === 'initialize') {
            assert.equal(msg.id, 1);
            send({id: msg.id, result: {capabilities: {textDocumentSync: 2, renameProvider: true, documentFormattingProvider: true}}});
        } else if (want === 'test/state') {
            assert.equal(msg.id, stateIds.shift());
            if (msg.id === 10) send({id: held, result: renameResult}); // After the host timed out.
            send({id: msg.id, result: true});
            if (msg.id === 7) send({result: renameResult, id: held});
        } else if (want === 'textDocument/rename') {
            // The oversized and queue-full requests consume IDs without sending.
            assert.equal(msg.id, renameIds.shift());
            assert.equal(json, `{"jsonrpc":"2.0","id":${msg.id},"method":"textDocument/rename","params":${rename.request.params}}`);
            assert.deepEqual(Array.from({length: msg.params.newName.length}, (_, at) => msg.params.newName.charCodeAt(at)), rename.name);
            if (msg.id === 5 || msg.id === 8) {
                send({id: msg.id, result: null});
            } else if (msg.id === 6 || msg.id === 9) {
                held = msg.id;
                if (msg.id === 9) send({method: 'test/held'});
            } else if (msg.id === 11) {
                const prefix = `{"jsonrpc":"2.0","id":${msg.id},"result":"`;
                sendBody(`${prefix}\\u00zz"}`);
                sendBody(Buffer.concat([Buffer.from(prefix), Buffer.from([0xff]), Buffer.from('"}')]));
                send({id: msg.id, jsonrpc: '1.0', result: renameResult});
                send({id: msg.id, result: renameResult, error: {code: -1, message: 'both'}});
                send({result: renameResult});
                send({id: String(msg.id), result: renameResult});
                send({id: msg.id, error: {code: 'not an integer', message: 'bad error'}});
                send({id: msg.id, method: 'test/peer'});
                send({id: msg.id, error: {code: -32800, message: 'cancelled', data: {reason: 'test'}}});
            } else {
                const [uri, edits] = Object.entries(renameResult.changes)[0];
                send({id: msg.id, result: {documentChanges: [
                    {textDocument: {uri, version: null}, edits}, {kind: 'delete', uri},
                ]}});
            }
        } else if (want === '$/cancelRequest') {
            assert.deepEqual(msg.params, {id: held});
        } else if (want === 'textDocument/formatting') {
            assert.equal(msg.id, formatIds.shift());
            assert.deepEqual(msg.params, format.params);
            send({id: msg.id, result: msg.id === 14 ? null : formatResult});
            if (msg.id === 15) send({id: msg.id, result: []}); // A scalar request stays pending after the invalid JSON.
        } else if (want === 'shutdown') {
            assert.equal(msg.id, 16);
            send({id: msg.id, result: null});
        }
    }
}
assert.equal(pending.length, 0, 'truncated frame');
assert.deepEqual(expected, [], 'missing frames');
