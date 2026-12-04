// node utf16_diagnostics.mjs <local pinned archives> > utf16_diagnostics.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-diagnostics-'));
const uri = 'file:///memory/diagnostic.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
const pos = (line, character) => ({line, character});
const diagnostic = (start, end, message, severity) => ({range: {start, end}, message, severity});
const pack = ({from, to, message, severity}) => [from, to, severity, units(message)];
const lines = doc => doc.toJSON().map(units);

try {
    const {pins, load} = pinnedModules(archives, scratch, {offline: true});
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {LSPClient, LSPPlugin, serverDiagnostics} = await load('@codemirror/lsp-client');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forEachDiagnostic, setDiagnosticsEffect} = await load('@codemirror/lint');
    const pin = pins.get('@codemirror/lsp-client');
    assert.equal(pin.version, '6.3.1');
    const initial = Text.of(['a😀\ud800\r\nz', 'x\ry', '']);
    emit({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, lines: lines(initial)});

    let receive, view, lsp, published;
    const client = new LSPClient({extensions: [serverDiagnostics()]});
    const [spec] = client.plugin(uri, 'plaintext')[0];
    function open(doc) {
        view = {
            state: EditorState.create({doc, extensions: EditorState.lineSeparator.of('||')}),
            plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
            dispatch(spec) {
                const tr = this.state.update(spec);
                this.state = tr.state;
                lsp.update(tr);
                const effect = tr.effects.find(e => e.is(setDiagnosticsEffect));
                if (effect) published = effect.value.map(pack);
            },
        };
        lsp = new LSPPlugin(view, spec.value.arg);
    }
    function step(name, action, input = {}) {
        published = null;
        action();
        const file = client.workspace.getFile(uri);
        const live = [];
        forEachDiagnostic(view.state, ({severity, message}, from, to) => {
            live.push(pack({from, to, severity, message}));
        });
        emit({name, ...input, published, live, version: file?.version ?? null,
            synced: file ? lines(lsp.syncedDoc) : null, draft: lines(view.state.doc),
            pending: file ? !lsp.unsyncedChanges.empty : null});
    }
    function push(name, diagnostics, version, target = uri) {
        const params = {uri: target, version, diagnostics};
        step(name, () => {
            try {
                receive(JSON.stringify({jsonrpc: '2.0', method: 'textDocument/publishDiagnostics', params}));
            } catch (error) {
                assert(error instanceof RangeError);
                assert.equal(published, null);
                published = 'invalid';
            }
        }, {push: {...params, diagnostics: diagnostics.map(item => ({...item, message: units(item.message)}))},
            paramsJSON: JSON.stringify(params)});
    }
    function edit(name, changes) {
        step(name, () => view.dispatch({changes}), {changes: changes.map(edit => ({...edit, insert: units(edit.insert)}))});
    }

    try {
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') queueMicrotask(() => receive(JSON.stringify({
                jsonrpc: '2.0', id: message.id, result: {capabilities: {textDocumentSync: 2}},
            })));
        }}).initializing;
        open(initial);
        const split = diagnostic(pos(0, 2), pos(0, 3), '\ud800\r\n😀\0\udc00<&');
        const removed = diagnostic(pos(1, 0), pos(1, 2), 'deleted by draft', 3);
        const invalid = diagnostic(pos(8, 0), pos(8, 0), 'no such line');
        push('missing version and severity', [split]);
        edit('simultaneous pending edits', [{from: 2, to: 2, insert: 'L||M'},
            {from: 3, to: 3, insert: '\udc00!'}, {from: 8, to: 10, insert: ''}]);
        edit('compose a second pending edit', [{from: 0, to: 0, insert: '?'}]);
        push('future version skips invalid range', [invalid], 1);
        push('unknown URI skips invalid range', [invalid], 0, 'file:///other');
        push('bad second item is atomic', [split, invalid], 0);
        push('null version and pending geometry', [
            diagnostic(pos(0, 1), pos(0, 2), 'ends before insertion', 1),
            {...split, severity: null},
            diagnostic(pos(0, 4), pos(0, 6), 'content CR and LF', 2),
            removed,
            diagnostic(pos(0, 7), pos(1, 0), 'stored break', 4),
            diagnostic(pos(2, 0), pos(2, 0), 'EOF', -1),
        ], null);
        step('sync', () => client.sync(), {sync: true});
        push('stale empty batch does not clear', [], 0);
        push('new version uses new stored lines', [diagnostic(pos(1, 0), pos(1, 1), 'M', 17)], 1);
        push('current empty batch clears', [], 1);
        edit('unsynced at close', [{from: 0, to: 0, insert: 'discard me'}]);
        step('close', () => { lsp.destroy(); lsp = null; }, {close: true});
        push('closed URI is ignored', [invalid], 1);
        step('reopen', () => open(initial), {reopen: true});
        push('closed lifetime version is stale', [invalid], 1);
        push('unversioned after reopen', [removed]);
    } finally {
        lsp?.destroy();
        client.disconnect();
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
