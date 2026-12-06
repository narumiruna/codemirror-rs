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
        ['source-sync-before-reply', 'definition', location(sourceUri, 0, 2, 0, 4), [
            {source: true, from: 0, insert: '!\ud800||', sync: true},
            {source: true, from: 5, insert: '^'},
        ]],
        ['source-sync-during-open-display', 'typeDefinition', cross, [
            {source: true, from: 0, insert: '\udc00||?', sync: true, duringDisplay: true},
        ]],
        ['source-sync-during-unopened-display', 'declaration', cross, [
            {source: true, from: 0, insert: '\ud800||?', sync: true, duringDisplay: true},
        ], 'detached'],
        // Split a surrogate pair. Map through a synchronized edit, an edit at
        // the mapped point, and one more edit while display is pending.
        ['mapped-first', 'typeDefinition', [cross, location(targetUri, 30, 0, 30, 1)], [
            {from: 0, insert: '!||', sync: true},
            {from: 4, insert: '^'},
            {from: 0, insert: '\udc00', duringDisplay: true},
        ]],
        ['single', 'implementation', location(targetUri, 1, 1, 1, 3)],
        ['open-target-out-of-bounds-end', 'declaration', location(targetUri, 0, 2, 123, 50)],
        ['detached-target-reversed-end', 'implementation', location(targetUri, 1, 1, 0, 0), [], 'detached'],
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
        const reply = (id, result) => {
            const frame = {jsonrpc: '2.0', id, result};
            receive(JSON.stringify(frame));
            return frame;
        };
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

        const sourceHead = 2;
        const source = mount(sourceUri, sourceDoc, sourceHead);
        let target = late ? null : mount(targetUri, targetDoc, 0);
        const display = client.workspace.displayFile.bind(client.workspace);
        let finishDisplay;
        client.workspace.displayFile = uri => {
            displayed.push(uri);
            return new Promise(finish => {
                finishDisplay = () => finish(late && uri === targetUri ? target : display(uri));
            });
        };
        const edit = step => {
            const view = step.source ? source : target;
            view.dispatch({changes: {from: step.from, insert: step.insert}});
            if (step.sync) client.sync();
        };
        const first = Array.isArray(result) ? result[0] : result;
        const sameFile = first?.uri === sourceUri;
        const sourceMapping = sameFile ? client.workspaceMapping() : null;
        try {
            assert(commands[kind](source));
            await tick();
            assert.equal(requests.length, 1);
            const [request] = requests;
            assert.equal(request.method, `textDocument/${kind}`);
            for (const step of editSteps.filter(step => !step.duringDisplay)) edit(step);
            const response = reply(request.id, result);
            await tick();
            if (!sameFile) assert.deepEqual(jumps, []);
            if (late) {
                assert(!client.workspace.getFile(targetUri));
                target = mount(targetUri, targetDoc, 0, late === 'attached');
            }
            for (const step of editSteps.filter(step => step.duringDisplay)) edit(step);
            finishDisplay?.();
            await tick();
            assert.deepEqual(displayed, first && !sameFile ? [first.uri] : []);
            assert.equal(jumps.length, sameFile || first?.uri === targetUri ? 1 : 0);
            emit({case: caseName, kind, request, response,
                edits: editSteps.map(step => ({...step, insert: units(step.insert)})),
                displayed, jumps, sourceHead, sourceLines: lines(source.state.doc),
                sourceVersion: client.workspace.getFile(sourceUri).version,
                ...(sourceMapping ? {draftRange: ['start', 'end'].map(key =>
                    sourceMapping.mapPosition(sourceUri, first.range[key]))} : {}),
                targetLines: lines(target.state.doc),
                targetVersion: client.workspace.getFile(targetUri)?.version ?? null,
                ...(late ? {late} : {})});
        } finally {
            sourceMapping?.destroy();
            LSPPlugin.get(source).destroy();
            if (target) LSPPlugin.get(target)?.destroy();
            client.disconnect();
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
