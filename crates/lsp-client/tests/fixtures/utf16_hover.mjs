// node crates/lsp-client/tests/fixtures/utf16_hover.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-hover-'));
const uri = 'file:///memory/hover.txt', otherUri = 'file:///memory/other.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const lines = doc => doc.toJSON().map(units);
const pos = (line, character) => ({line, character});
const range = (start, end) => ({start, end});
const emit = row => console.log(JSON.stringify(row));
const tick = () => new Promise(resolve => setImmediate(resolve));
const packContent = content => typeof content === 'string' ? {string: units(content)} :
    'kind' in content ? {kind: content.kind, value: units(content.value)} :
    {language: units(content.language), value: units(content.value)};
const packResult = result => result === null ? null : {...result, contents: Array.isArray(result.contents) ?
    result.contents.map(packContent) : [packContent(result.contents)]};

try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const pin = pins.get('@codemirror/lsp-client');
    assert.equal(pin.version, '6.3.1');
    const {LSPClient, LSPPlugin, hoverTooltips} = await load(pin.name);
    const {EditorState, Text} = await load('@codemirror/state');
    const doc = Text.of(['a😀\ud800\r\nZ', 'x\ry', '']);
    const capabilities = {hoverProvider: true, textDocumentSync: 2};
    emit({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, otherUri, lines: lines(doc)});

    const span = range(pos(0, 2), pos(1, 1));
    const plain = {kind: 'plaintext', value: '\ud800\r\n😀\0\udc00<&'};
    const markdown = {kind: 'markdown', value: '**\udc00**\n```txt\n\ud800\n```'};
    const code = {language: 'txt\ud800', value: '\udc00\0\r\n😀'};
    const hover = {range: span, contents: plain};
    const edit = (from, to, insert, other = false) => ({from, to, insert, other});
    const insert = edit(0, 0, '?||\udc00');
    for (const {name, offset, result, before, after = []} of [
        {name: 'split pair and cross stored break', offset: 2, result: hover},
        {name: 'content LF and no range', offset: 5, result: {contents: markdown}},
        {name: 'stored break and null range', offset: 7, result: {range: null, contents: code}},
        {name: 'after stored break and legacy Markdown', offset: 8, result: {contents: '*\ud800*\n\udc00'}},
        {name: 'EOF and ordered MarkedStrings', offset: 12, result: {
            range: range(pos(2, 0), pos(2, 0)), contents: ['*\udc00*', code, ''],
        }},
        {name: 'empty contents', offset: 0, result: {contents: []}},
        {name: 'past EOF', offset: 13, result: null},
        {name: 'column spills into another line', offset: 2, result: {...hover, range: range(pos(0, 0), pos(0, 8))}},
        {name: 'reversed range', offset: 2, result: {...hover, range: range(pos(1, 0), pos(0, 2))}},
        {name: 'missing line', offset: 2, result: {...hover, range: range(pos(0, 0), pos(3, 0))}},
        {name: 'sync before request', offset: 6, before: edit(0, 0, '?!||\udc00'),
            result: {...hover, range: range(pos(1, 3), pos(1, 4))}},
        {name: 'pending source edit', offset: 2, result: hover, after: [insert]},
        {name: 'pending source edit without range', offset: 2, result: {contents: plain}, after: [insert]},
        {name: 'pending edit cancels out', offset: 2, result: hover, after: [insert, edit(0, 3, '')]},
        {name: 'synced source edit', offset: 2, result: hover, after: [insert, {sync: true}]},
        {name: 'unrelated edit and sync', offset: 2, result: hover, after: [edit(0, 0, '!', true), {sync: true}]},
        {name: 'null result after source edit', offset: 2, result: null, after: [insert]},
    ]) {
        const client = new LSPClient({highlightLanguage() { throw new Error('unexpected highlighting'); }});
        const wire = [];
        let receive;
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {capabilities}));
            else wire.push(message);
        }}).initializing;

        function open(uri, doc) {
            const [spec] = client.plugin(uri, 'plaintext')[0];
            const view = {
                state: EditorState.create({doc, extensions: EditorState.lineSeparator.of('||')}),
                dom: {addEventListener() {}, removeEventListener() {}},
                plugin(key) { return key === spec.value.plugin ? lsp : null; },
            };
            const lsp = new LSPPlugin(view, spec.value.arg);
            lsp.docToHTML = () => { throw new Error('unexpected rendering'); };
            return {view, lsp};
        }
        const source = open(uri, doc), other = open(otherUri, Text.empty);
        // Call only the pinned LSP source, not the view activation or render callback.
        // This isolates raw reply mapping from the view plugin's pending-hover invalidation.
        const probe = hoverTooltips().extension[1].create(source.view);
        const request = probe.source;
        probe.destroy();
        function step(step) {
            if (step.sync) {
                client.sync();
                return step;
            }
            const {from, to, insert, other: useOther} = step;
            const {view, lsp} = useOther ? other : source;
            const text = view.state.toText(insert);
            const tr = view.state.update({changes: {from, to, insert: text}});
            view.state = tr.state;
            lsp.update(tr);
            return {from, to, lines: lines(text), other: useOther};
        }
        try {
            const row = {name, offset, before: before && step(before)};
            // Observe the reply actually decoded by the client without rendering it.
            const send = client.request.bind(client);
            client.request = (method, params) => send(method, params).then(result => {
                row.reply = packResult(result);
                row.replyJSON = JSON.stringify(result);
                return result;
            });
            let pending;
            try {
                pending = request(source.view, offset, 1);
            } catch (error) {
                assert(error instanceof RangeError, name);
                assert.equal(name, 'past EOF');
                await tick();
                assert(!wire.some(message => message.method === 'textDocument/hover'));
                emit({...row, upstream: 'invalid offset'});
                continue;
            }
            await tick();
            const {method, id, params} = wire.at(-1);
            assert.equal(method, 'textDocument/hover');
            const flushed = wire.filter(msg => msg.method === 'textDocument/didChange');
            if (before) {
                assert.equal(flushed.length, 1);
                assert(wire.indexOf(flushed[0]) < wire.length - 1);
                const {textDocument, contentChanges: [{text}]} = flushed[0].params;
                row.flushed = {textDocument, text: units(text)};
            } else {
                assert.equal(flushed.length, 0);
            }
            row.request = {method, params, version: client.workspace.getFile(uri).version};
            row.after = after.map(step);
            row.current = client.workspace.getFile(uri).version;
            row.pending = !source.lsp.unsyncedChanges.empty;
            reply(id, result);
            try {
                const mapped = await pending;
                row.upstream = mapped ? [mapped.pos, mapped.end] : null;
            } catch (error) {
                assert(error instanceof RangeError, name);
                row.upstream = 'invalid range';
            }
            emit(row);
        } finally {
            source.lsp.destroy();
            other.lsp.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
