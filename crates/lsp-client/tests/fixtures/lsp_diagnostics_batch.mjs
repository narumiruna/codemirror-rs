// Capture with capture_browser_fixture.mjs <archives> <headless-chrome> @codemirror/lsp-client <this-file>.
import {LSPClient, serverDiagnostics} from '@codemirror/lsp-client';
import {forEachDiagnostic} from '@codemirror/lint';
import {EditorView} from '@codemirror/view';

const uri = 'file:///memory/batch.txt', source = 'abcde';
const capabilities = {textDocumentSync: 2};
const prefix = [0, 0, 'X'], edits = [[0, 0, 'X'], [1, 4, '']];
const notification = {jsonrpc: '2.0', method: 'textDocument/publishDiagnostics', params: {
    uri, version: 0, diagnostics: [{range: {start: {line: 0, character: 1},
        end: {line: 0, character: 2}}, message: 'old span'}],
}};
const rows = [{uri, source, capabilities, prefix, edits, notification}];
for (const batched of [true, false]) {
    let receive;
    const client = new LSPClient({extensions: [serverDiagnostics()]});
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({
            jsonrpc: '2.0', id: message.id, result: {capabilities},
        })));
    }}).initializing;
    const view = new EditorView({doc: source, extensions: client.plugin(uri, 'plaintext')});
    const spec = ([from, to, insert]) => ({changes: {from, to, insert}});
    try {
        // Leave the prefix pending, then compose the two later edits as a
        // single view update or as two separate updates, without syncing.
        view.dispatch(spec(prefix));
        if (batched) {
            const first = view.state.update(spec(edits[0]));
            view.update([first, first.state.update(spec(edits[1]))]);
        } else {
            for (const edit of edits) view.dispatch(spec(edit));
        }
        receive(JSON.stringify(notification));
        const ranges = [];
        forEachDiagnostic(view.state, (_, from, to) => ranges.push([from, to]));
        if (ranges.length !== 1) throw Error('expected one diagnostic');
        rows.push({batched, draft: view.state.doc.toString(), ranges});
    } finally {
        view.destroy();
        client.disconnect();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
