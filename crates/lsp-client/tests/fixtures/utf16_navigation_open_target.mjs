// node crates/lsp-client/tests/fixtures/utf16_navigation_open_target.mjs <local pinned archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'lsp-utf16-open-target-'));
const sourceUri = 'file:///memory/source.txt', targetUri = 'file:///memory/target.txt';
const unavailable = 'file:///memory/not-open.txt';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const lines = doc => doc.toJSON().map(units);
const location = (uri, line, character, endLine, endCharacter) => ({uri, range: {
    start: {line, character}, end: {line: endLine, character: endCharacter},
}});
const tick = () => new Promise(resolve => setImmediate(resolve));
const emit = row => console.log(JSON.stringify(row));

try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const name = '@codemirror/lsp-client';
    const pin = pins.get(name);
    assert.equal(pin.version, '6.3.1');
    const {LSPClient, LSPPlugin, jumpToDeclaration, jumpToDefinition,
        jumpToImplementation, jumpToTypeDefinition} = await load(name);
    const {EditorState, Text} = await load('@codemirror/state');
    const commands = {definition: jumpToDefinition, declaration: jumpToDeclaration,
        implementation: jumpToImplementation, typeDefinition: jumpToTypeDefinition};
    const sourceDoc = Text.of(['s😀\udc00\r\nx', 'tail']);
    const targetDoc = Text.of(['x😀\ud800\r\nz', 'é\rn', '']);
    const capabilities = {textDocumentSync: 2,
        ...Object.fromEntries(Object.keys(commands).map(kind => [`${kind}Provider`, true]))};
    emit({package: `${name}@${pin.version}`, integrity: pin.integrity, sourceUri, targetUri,
        sourceLines: lines(sourceDoc), targetLines: lines(targetDoc), capabilities});

    const cross = location(targetUri, 0, 2, 1, 1);
    const same = location(sourceUri, 0, 3, 0, 4);
    for (const [caseName, kind, result, editSteps = [], late] of [
        // Split a surrogate pair. Map through a synchronized edit, an edit at
        // the mapped point, and one more edit while display is pending.
        ['mapped-first', 'typeDefinition', [cross, location(targetUri, 30, 0, 30, 1)], [
            {from: 0, insert: '!||', sync: true},
            {from: 4, insert: '^'},
            {from: 0, insert: '\udc00', duringDisplay: true},
        ]],
        ['single', 'implementation', location(targetUri, 1, 1, 1, 3)],
        ['unavailable-first', 'declaration', [location(unavailable, 0, 0, 0, 0), same]],
        ['detached-display', 'definition', [cross, same], [], 'detached'],
        ['attached-during-display', 'declaration', cross, [], 'attached'],
        ['edited-during-display', 'implementation', cross, [
            {from: 0, insert: '!\n', duringDisplay: true},
        ], 'detached'],
        ['empty', 'definition', []],
        ['null', 'definition', null],
    ]) {
        const client = new LSPClient();
        const requests = [], displayed = [], jumps = [];
        let receive;
        const reply = (id, result) => receive(JSON.stringify({jsonrpc: '2.0', id, result}));
        await client.connect({subscribe(fn) { receive = fn; }, unsubscribe() {}, send(raw) {
            const message = JSON.parse(raw);
            if (message.method === 'initialize') {
                assert(!message.params.capabilities.textDocument[kind].linkSupport);
                queueMicrotask(() => reply(message.id, {capabilities}));
            } else if ('id' in message) requests.push(message);
        }}).initializing;

        function mount(uri, doc, head, attach = true) {
            const [spec] = attach ? client.plugin(uri, 'plaintext')[0] : [];
            const view = {
                state: EditorState.create({doc, selection: {anchor: 0, head},
                    extensions: EditorState.lineSeparator.of('||')}),
                plugin(key) { return key === spec?.value.plugin ? plugin : null; },
                dispatch(spec) {
                    const tr = this.state.update(spec);
                    this.state = tr.state;
                    plugin?.update(tr);
                    if (tr.isUserEvent('select.definition')) {
                        const {anchor, head} = tr.state.selection.main;
                        jumps.push({uri, anchor, head, scroll: tr.scrollIntoView, changed: tr.docChanged});
                    }
                },
            };
            const plugin = spec && new LSPPlugin(view, spec.value.arg);
            return view;
        }

        const source = mount(sourceUri, sourceDoc, 2);
        let target = late ? null : mount(targetUri, targetDoc, 0);
        const display = client.workspace.displayFile.bind(client.workspace);
        let finishDisplay;
        client.workspace.displayFile = uri => {
            displayed.push(uri);
            return new Promise(finish => {
                finishDisplay = () => finish(late && uri === targetUri ? target : display(uri));
            });
        };
        const editTarget = ({from, insert, sync}) => {
            target.dispatch({changes: {from, insert}});
            if (sync) client.sync();
        };
        try {
            assert(commands[kind](source));
            await tick();
            assert.equal(requests.length, 1);
            const [{id, method, params}] = requests;
            assert.equal(method, `textDocument/${kind}`);
            for (const step of editSteps.filter(step => !step.duringDisplay)) editTarget(step);
            reply(id, result);
            await tick();
            assert.deepEqual(jumps, []);
            if (late) {
                assert(!client.workspace.getFile(targetUri));
                target = mount(targetUri, targetDoc, 0, late === 'attached');
            }
            for (const step of editSteps.filter(step => step.duringDisplay)) editTarget(step);
            finishDisplay?.();
            await tick();
            const first = Array.isArray(result) ? result[0] : result;
            assert.deepEqual(displayed, first ? [first.uri] : []);
            assert.equal(jumps.length, first?.uri === targetUri ? 1 : 0);
            emit({case: caseName, kind, method, params, result,
                edits: editSteps.map(step => ({...step, insert: units(step.insert)})),
                displayed, jumps, sourceHead: source.state.selection.main.head,
                targetLines: lines(target.state.doc),
                targetVersion: client.workspace.getFile(targetUri)?.version ?? null,
                ...(late ? {late} : {})});
        } finally {
            LSPPlugin.get(source).destroy();
            if (target) LSPPlugin.get(target)?.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
