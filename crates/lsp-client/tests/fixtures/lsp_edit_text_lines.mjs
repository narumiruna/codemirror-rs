// Capture with capture_browser_fixture.mjs <archives> <headless-chrome> @codemirror/lsp-client <this-file>.
import {LSPClient, formatDocument, renameSymbol} from '@codemirror/lsp-client';
import {EditorState, Text} from '@codemirror/state';
import {EditorView, getDialog} from '@codemirror/view';

const uri = 'file:///memory/source.txt', target = 'file:///memory/target.txt';
const sourceLines = ['🐙first\r', 'xy\r\nword', 'tail'];
const targetLines = ['prefix\r', 'x\r\nword', 'last'];
const raw = 'raw\nword';
const capabilities = {documentFormattingProvider: true, renameProvider: true,
    textDocumentSync: {openClose: true, change: 2}};
const position = (line, character) => ({line, character});
const edit = (line, from, to, newText) => ({range: {start: position(line, from), end: position(line, to)}, newText});
const rows = [{uri, target, sourceLines, targetLines, raw, capabilities}];
for (const [name, result] of [
    ['format', [edit(0, sourceLines[0].length - 1, sourceLines[0].length, ' END||new\r\ncontent'),
        edit(1, 4, 8, 'formatted')]],
    ['rename', {changes: {[uri]: [edit(1, 4, 8, 'renamed')], [target]: [edit(1, 3, 7, 'target||next\rLF')]}}],
    ['raw-format', [edit(1, 0, 4, 'formatted')]],
]) {
    const replyReady = Promise.withResolvers(), replyApplied = Promise.withResolvers();
    const records = {}, opens = [];
    let receive;
    const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
    const client = new LSPClient();
    await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
        const message = JSON.parse(raw);
        if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
        else if (message.method === 'textDocument/didOpen') opens.push(message);
        else if (message.method === 'textDocument/formatting' || message.method === 'textDocument/rename') {
            replyReady.resolve(message);
            queueMicrotask(() => reply(message.id, result));
        }
    }}).initializing;
    const mount = (path, lines, head = 0) => new EditorView({parent: document.body,
        state: EditorState.create({doc: lines === null ? raw : Text.of(lines), selection: {anchor: head},
            extensions: [client.plugin(path, 'plaintext'), lines === null ? [] : EditorState.lineSeparator.of('||')]}),
        dispatchTransactions(transactions, view) {
            view.update(transactions);
            for (const tr of transactions) {
                if (!tr.docChanged) continue;
                const changes = [];
                const encoding = new TextEncoder();
                const oldByte = at => encoding.encode(tr.startState.doc.sliceString(0, at)).length;
                tr.changes.iterChanges((from, to, _a, _b, insert) => changes.push([oldByte(from), oldByte(to), insert.toJSON()]), true);
                records[path] = {lines: tr.newDoc.toJSON(), changes,
                    selection: encoding.encode(tr.newDoc.sliceString(0, tr.newSelection.main.head)).length};
                if (name !== 'rename' || records[uri] && records[target]) replyApplied.resolve();
            }
        }});
    const head = name === 'rename' ? sourceLines[0].length + 1 + 5 : 0;
    const source = mount(uri, name === 'raw-format' ? null : sourceLines, head);
    const second = name === 'rename' ? mount(target, targetLines) : null;
    try {
        if (name === 'rename') {
            if (!renameSymbol(source)) throw Error('rename command declined');
            const form = getDialog(source, 'cm-lsp-rename-panel').dom.querySelector('form');
            form.elements.namedItem('name').value = 'renamed';
            form.dispatchEvent(new Event('submit', {bubbles: true, cancelable: true}));
        } else if (!formatDocument(source)) {
            throw Error('format command declined');
        }
        const request = await replyReady.promise;
        await replyApplied.promise;
        const offset = new TextEncoder().encode(Text.of(sourceLines).sliceString(0, head)).length;
        rows.push({name, opens, method: request.method, params: request.params, result, offset, records});
    } finally {
        source.destroy();
        second?.destroy();
        client.disconnect();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
