// Bounded local stdio peer for the managed session integration test.
import assert from 'node:assert/strict';

const expected = ['initialize', 'initialized', 'textDocument/didOpen', 'textDocument/definition',
    'textDocument/didOpen', 'textDocument/rename', 'textDocument/didChange', 'textDocument/didChange'];
const timer = setTimeout(() => process.exit(1), 10000);
const range = {start: {line: 0, character: 1}, end: {line: 0, character: 2}};
let buffer = Buffer.alloc(0);
for await (const chunk of process.stdin) {
    buffer = Buffer.concat([buffer, chunk]);
    while (true) {
        const sep = buffer.indexOf('\r\n\r\n');
        if (sep < 0) break;
        const [, length] = /^Content-Length: (\d+)$/.exec(buffer.subarray(0, sep).toString());
        const end = sep + 4 + Number(length);
        if (end > buffer.length) break;
        const {method, params, id} = JSON.parse(buffer.subarray(sep + 4, end));
        buffer = buffer.subarray(end);
        assert.equal(method, expected.shift());
        let result;
        if (method === 'initialize') result = {capabilities: {textDocumentSync: 2, definitionProvider: true, renameProvider: true}};
        if (method === 'textDocument/definition') result = {uri: 'memory:b', range};
        if (method === 'textDocument/didOpen' && params.textDocument.uri === 'memory:b') {
            assert.equal(params.textDocument.text, '\ud800bc');
        }
        if (method === 'textDocument/rename') {
            assert.equal(params.newName, '\udc00é');
            result = {changes: Object.fromEntries(['memory:a', 'memory:b'].map(uri =>
                [uri, [{range, newText: params.newName}]]))};
        }
        if (method === 'textDocument/didChange') {
            const uri = params.textDocument.uri;
            assert.equal(uri, expected.length ? 'memory:a' : 'memory:b');
            assert.deepEqual(params.contentChanges, [{text: (expected.length ? 'a' : '\ud800') + '\udc00éc'}]);
        }
        if (result) {
            const data = JSON.stringify({jsonrpc: '2.0', id, result});
            process.stdout.write(`Content-Length: ${Buffer.byteLength(data)}\r\n\r\n${data}`);
        }
    }
}
assert.deepEqual(expected, []);
assert.equal(buffer.length, 0);
clearTimeout(timer);
