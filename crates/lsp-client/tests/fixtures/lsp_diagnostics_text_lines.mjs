// Capture with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs:
// <archive-root> <chrome> @codemirror/lsp-client crates/lsp-client/tests/fixtures/lsp_diagnostics_text_lines.mjs
import {Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {forEachDiagnostic} from '@codemirror/lint';
import {LSPClient, serverDiagnostics} from '@codemirror/lsp-client';

const capabilities = {textDocumentSync: 2};
const trace = [{package: '@codemirror/lsp-client@6.3.1',
    integrity: 'sha512-8uCLbozDGJKxEHKkPy3np4dNOvN1sLkRogsFkqm9QSK5nWwPktiqIeh+c9PWD1P3PUwnCgwfS1YWWNuuyts/dw==',
    capabilities}];
const wire = [];
let receive;
const client = new LSPClient({extensions: [serverDiagnostics()]});
await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
    const message = JSON.parse(raw);
    if (message.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({
        jsonrpc: '2.0', id: message.id, result: {capabilities}
    })));
    else if (message.method.startsWith('textDocument/')) wire.push(message);
}}).initializing;

const boundary = ['a😀\r', 'éz'];
const sameLine = ['a😀\r\néz', 'tail'];
const item = (startLine, start, endLine, end, message, severity) => ({
    range: {start: {line: startLine, character: start}, end: {line: endLine, character: end}},
    message, severity
});
const bytes = (doc, pos) => new TextEncoder().encode(doc.sliceString(0, pos)).length;
try {
    for (const {name, lines, raw, edits = [], version, diagnostics} of [
        {name: 'content-cr-at-stored-lf', lines: boundary, version: 0,
            diagnostics: [item(0, 3, 0, 4, '<b>content CR</b>')]},
        {name: 'same-line-crlf', lines: sameLine,
            diagnostics: [item(0, 5, 0, 6, 'after content CRLF', 2), item(1, 0, 1, 4, 'next stored line', 3)]},
        // Move the draft to different lines and insert at both endpoints.
        // Left association includes the fox at the start and excludes the question mark at the end.
        {name: 'pending-left-association', lines: boundary, version: 0,
            edits: [{from: 0, insert: '!\n'}, {from: 4, insert: '🦊'}, {from: 6, insert: '?'}],
            diagnostics: [item(0, 4, 1, 1, 'before sync', 4)]},
        {name: 'raw-string', raw: sameLine.join('\n'), version: null,
            diagnostics: [item(1, 0, 1, 1, 'after a real line break')]},
    ]) {
        const uri = `file:///memory/${name}.txt`;
        const view = new EditorView({doc: raw ?? Text.of(lines), extensions: client.plugin(uri, 'plaintext')});
        try {
            const initial = view.state.doc;
            if (edits.length) view.dispatch({changes: edits});
            const notification = {jsonrpc: '2.0', method: 'textDocument/publishDiagnostics',
                params: {uri, version, diagnostics}};
            // Deliver synchronously, before the diagnostics auto-sync timer can run.
            receive(JSON.stringify(notification));
            await Promise.resolve(); // Drain outbound notifications, not timers.
            const [didOpen] = wire;
            if (wire.length !== 1 || didOpen.method !== 'textDocument/didOpen') throw Error('expected only didOpen');
            const draft = view.state.doc;
            const published = [];
            forEachDiagnostic(view.state, (d, from, to) => published.push({
                from: bytes(draft, from), to: bytes(draft, to), message: d.message, severity: d.severity
            }));
            trace.push({name, lines, raw, didOpen, notification, published, draft: draft.toString(),
                edits: edits.map(({from, insert}) => ({from: bytes(initial, from), insert}))});
        } finally {
            view.destroy();
            await Promise.resolve();
            wire.length = 0;
        }
    }
} finally {
    client.disconnect();
}
globalThis.nativeSupport = trace.map(value => JSON.stringify(value));
