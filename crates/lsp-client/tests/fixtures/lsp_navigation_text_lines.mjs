// node crates/lsp-client/tests/fixtures/lsp_navigation_text_lines.mjs <populated-archive-root>
// Use the local SHA-512 pins. For offline replay, expose tar and gzip but not curl on PATH.
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-navigation-text-lines-')));
try {
    const name = '@codemirror/lsp-client';
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {LSPClient, LSPPlugin, jumpToDefinition, jumpToDeclaration, jumpToImplementation,
        jumpToTypeDefinition} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const pin = pins.get(name);
    const commands = {definition: jumpToDefinition, declaration: jumpToDeclaration,
        implementation: jumpToImplementation, typeDefinition: jumpToTypeDefinition};
    const capabilities = Object.fromEntries(Object.keys(commands).map(kind => [`${kind}Provider`, true]));
    const uri = 'file:///memory/source.txt', targetUri = 'file:///memory/target.txt';
    const newUri = 'file:///memory/new.txt';
    const sourceLines = ['s😀\r', 'a\r\nword', 'end'], targetLines = ['x\ry', 'é😀\r\nitem'];
    const newLines = ['xx\r😀', 'unseen'];
    const range = (line, character, endLine, endCharacter) => ({start: {line, character},
        end: {line: endLine, character: endCharacter}});
    const same = {uri, range: range(0, 4, 1, 1)};
    const other = {uri: targetUri, range: range(1, 5, 1, 9)};
    const fresh = {uri: newUri, range: range(0, 3, 0, 5)};
    const link = {targetUri, targetRange: other.range, targetSelectionRange: other.range};
    const bytes = (state, pos) => Buffer.byteLength(state.doc.sliceString(0, pos));
    const tick = () => new Promise(resolve => setImmediate(resolve));
    console.log(JSON.stringify({package: `${name}@${pin.version}`, integrity: pin.integrity,
        uri, targetUri, newUri, capabilities, sourceLines, targetLines, newLines}));

    for (const step of [
        // The head splits CRLF in the flattened string, but is at a stored line end.
        {name: 'same-file', kind: 'definition', point: 4, result: same},
        {name: 'mapped-target', kind: 'declaration', point: 9, result: [other, same], targetInsert: '猫\n'},
        {name: 'stored-source', kind: 'implementation', point: 9, result: other},
        {name: 'string-source', kind: 'implementation', point: 7, rawSource: true, result: other},
        {name: 'new-path', kind: 'typeDefinition', point: 9, result: [fresh, same]},
        {name: 'location-link', kind: 'definition', point: 9, result: [link]},
    ]) {
        const {kind, point, result, rawSource, targetInsert} = step;
        let receive;
        const wire = [];
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        const client = new LSPClient();
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                assert.notEqual(message.params.capabilities.textDocument[kind].linkSupport, true);
                queueMicrotask(() => reply(message.id, {capabilities}));
            } else if (message.method.startsWith('textDocument/')) wire.push(message);
        }}).initializing;

        const jumps = [];
        function mount(uri, doc, head = 0, attach = true) {
            const [spec] = client.plugin(uri, 'plaintext')[0];
            const view = {
                state: EditorState.create({doc, selection: {anchor: 0, head}}),
                plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
                dispatch(spec) {
                    const tr = this.state.update(spec);
                    this.state = tr.state;
                    lsp?.update(tr);
                    if (tr.isUserEvent('select.definition')) {
                        const {anchor, head} = this.state.selection.main;
                        jumps.push({uri, anchor: bytes(this.state, anchor), head: bytes(this.state, head),
                            scrollIntoView: tr.scrollIntoView});
                    }
                },
            };
            let lsp;
            if (attach) lsp = new LSPPlugin(view, spec.value.arg);
            return view;
        }
        const source = mount(uri, rawSource ? sourceLines.join('\n') : Text.of(sourceLines), point);
        const target = mount(targetUri, Text.of(targetLines));
        const displayed = [];
        const displayFile = client.workspace.displayFile.bind(client.workspace);
        client.workspace.displayFile = uri => {
            displayed.push(uri ?? null);
            return uri === newUri ? Promise.resolve(mount(uri, Text.of(newLines), 0, false)) : displayFile(uri);
        };
        try {
            await tick();
            const opens = wire.splice(0);
            assert.deepEqual(opens.map(m => m.method), ['textDocument/didOpen', 'textDocument/didOpen']);
            const byteOffset = bytes(source.state, point);
            assert.ok(commands[kind](source));
            await tick();
            assert.equal(wire.length, 1);
            const [request] = wire;
            assert.equal(request.method, `textDocument/${kind}`);
            const mapping = client.workspaceMapping();
            if (targetInsert) target.dispatch({changes: {from: 0, insert: targetInsert}});
            reply(request.id, result);
            await tick();
            // The jump only uses the start. Record the real mapping for both endpoints.
            const mapped = (Array.isArray(result) ? result : [result]).map(({uri: path, range}) => {
                if (path !== uri && path !== targetUri) return null;
                const {state} = path === uri ? source : target;
                return [bytes(state, mapping.mapPosition(path, range.start, 1)),
                    bytes(state, mapping.mapPosition(path, range.end, -1))];
            });
            mapping.destroy();
            console.log(JSON.stringify({...step, byteOffset, opens, method: request.method,
                params: request.params, mapped, displayed, jumps}));
        } finally {
            LSPPlugin.get(source).destroy();
            LSPPlugin.get(target).destroy();
            await tick();
            client.disconnect();
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
