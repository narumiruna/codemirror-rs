// node crates/lsp-client/tests/fixtures/utf16_navigation.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-navigation-'));
const uri = 'file:///memory/source.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const lines = doc => doc.toJSON().map(units);
const pos = (line, character) => ({line, character});
const range = (start, end) => ({start, end});
const tick = () => new Promise(resolve => setImmediate(resolve));
const emit = row => console.log(JSON.stringify(row));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const name = '@codemirror/lsp-client';
    const pin = pins.get(name);
    assert.equal(pin.version, '6.3.1');
    const {LSPClient, LSPPlugin, jumpToDefinition, jumpToDeclaration, jumpToImplementation, jumpToTypeDefinition} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const commands = {definition: jumpToDefinition, declaration: jumpToDeclaration, implementation: jumpToImplementation, typeDefinition: jumpToTypeDefinition};
    const doc = Text.of(['a😀\ud800\r\nZ', 'x\ry', '']);
    emit({package: `${name}@${pin.version}`, integrity: pin.integrity, uri, lines: lines(doc)});

    for (const {kind, offset, location, updates} of [
        {kind: 'definition', offset: 2, location: range(pos(0, 2), pos(0, 5)), updates: [
            {changes: [{from: 2, to: 2, insert: 'L||M'}, {from: 5, to: 5, insert: '\udc00'}]},
            {changes: [{from: 0, to: 0, insert: '?'}]},
            {changes: [{from: 0, to: 0, insert: 'blocked'}], userEvent: 'blocked'},
        ]},
        {kind: 'declaration', offset: 5, location: range(pos(0, 4), pos(1, 1)), updates: [
            {changes: [{from: 3, to: 6, insert: 'D'}]},
            {changes: [{from: 6, to: 8, insert: ''}]},
        ]},
        {kind: 'implementation', offset: 7, location: range(pos(2, 0), pos(2, 0)), updates: [
            {changes: [{from: 12, to: 12, insert: '!||\ud800'}]},
        ]},
        {kind: 'typeDefinition', offset: 9, location: range(pos(1, 0), pos(1, 3)), updates: [
            {changes: [{from: 7, to: 7, insert: '💡||'}]},
        ]},
    ]) {
        const client = new LSPClient();
        client.workspace.displayFile = () => { throw new Error('unexpected URI lookup'); };
        const requests = [];
        let receive, plugin, mapping, jump;
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        const [spec] = client.plugin(uri, 'plaintext')[0];
        const view = {
            state: EditorState.create({doc, selection: {anchor: 0, head: offset}, extensions: [
                EditorState.lineSeparator.of('||'), EditorState.changeFilter.of(tr => !tr.isUserEvent('blocked')),
            ]}),
            plugin(key) { return key === spec.value.plugin ? plugin : null; },
            dispatch(update) {
                const tr = this.state.update(update);
                this.state = tr.state;
                plugin.update(tr);
                if (tr.isUserEvent('select.definition')) {
                    assert(tr.scrollIntoView);
                    assert.equal(tr.state.selection.main.anchor, tr.state.selection.main.head);
                    jump = tr.state.selection.main.head;
                }
            },
        };
        try {
            const capability = `${kind}Provider`;
            await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
                const message = JSON.parse(raw);
                if (message.method === 'initialize') queueMicrotask(() => reply(message.id, {
                    capabilities: {textDocumentSync: 2, [capability]: true},
                }));
                else if (message.method.startsWith('textDocument/') && 'id' in message) requests.push(message);
            }}).initializing;
            plugin = new LSPPlugin(view, spec.value.arg);
            assert(commands[kind](view));
            await tick();
            assert.equal(requests.length, 1);
            const [{id, method, params}] = requests;
            assert.equal(method, `textDocument/${kind}`);
            mapping = client.workspaceMapping();
            const endpoints = () => [mapping.mapPosition(uri, location.start), mapping.mapPosition(uri, location.end)];
            const source = endpoints();
            const version = client.workspace.getFile(uri).version;
            for (const update of updates) view.dispatch(update);
            assert.equal(client.workspace.getFile(uri).version, version);
            assert(!plugin.unsyncedChanges.empty);
            const draft = endpoints();
            reply(id, {uri, range: location});
            await tick();
            assert.equal(jump, draft[0]);
            emit({kind, offset, capability, method, params, version, location, updates: updates.map(update => ({
                ...update, changes: update.changes.map(edit => ({...edit, insert: units(edit.insert)})),
            })), source, draft, draftLines: lines(view.state.doc), jump});
        } finally {
            mapping?.destroy();
            plugin?.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
