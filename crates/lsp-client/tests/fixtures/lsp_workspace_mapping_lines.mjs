// node crates/lsp-client/tests/fixtures/lsp_workspace_mapping_lines.mjs <populated-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'lsp-workspace-mapping-lines-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const pin = pins.get('@codemirror/lsp-client');
    const {LSPClient, LSPPlugin} = await load(pin.name);
    const {EditorState, MapMode, Text} = await load('@codemirror/state');
    const uri = 'file:///memory/mapping.txt';
    const lines = ['a😀\r', 'é\rQ\r\n字😀b', ''];
    const client = new LSPClient();
    const [spec] = client.plugin(uri, 'plaintext')[0];
    // Real attachment and workspace mapping. No DOM or server is needed.
    const view = {
        state: EditorState.create({doc: Text.of(lines)}),
        plugin(plugin) { return plugin === spec.value.plugin ? lsp : null; },
    };
    const lsp = new LSPPlugin(view, spec.value.arg);
    const mappings = new Map();
    const bytes = (doc, pos) => Buffer.byteLength(doc.sliceString(0, pos));
    const probe = (mapping, line, character, assoc = -1, mode = 'Simple') =>
        ({mapping, position: {line, character}, assoc, mode});
    function step(name, {edit, sync, capture}, probes) {
        const row = {name};
        if (edit) {
            const {doc} = view.state;
            row.edit = {from: bytes(doc, edit.from), to: bytes(doc, edit.to), insert: edit.insert};
            const tr = view.state.update({changes: edit});
            view.state = tr.state;
            lsp.update({docChanged: tr.docChanged, changes: tr.changes});
        }
        if (sync) {
            row.sync = true;
            client.sync();
        }
        if (capture) {
            row.capture = capture;
            mappings.set(capture, client.workspaceMapping());
        }
        row.probes = probes.map(query => {
            const {mapping, position, assoc, mode} = query;
            const utf16 = mappings.get(mapping).mapPosition(uri, position, assoc, MapMode[mode]);
            const byte = utf16 === null ? null : bytes(view.state.doc, utf16);
            return {...query, utf16, byte};
        });
        console.log(JSON.stringify(row));
    }

    try {
        console.log(JSON.stringify({package: `${pin.name}@${pin.version}`, integrity: pin.integrity, uri, lines}));
        step('stored-lines', {capture: 'original'}, [
            probe('original', 0, 4), // The CR is content. The LF is a stored break.
            probe('original', 1, 4), // Between the CR and LF in content.
            probe('original', 1, 8), // After the supplementary letter.
            probe('original', 2, 0), // Start of the trailing empty stored line.
        ]);
        const at = view.state.doc.line(2).from + 4;
        step('capture-with-pending-insert', {
            edit: {from: at, to: at, insert: '界😀'}, capture: 'pending',
        }, [
            probe('original', 1, 4), probe('original', 1, 4, 1),
            probe('pending', 1, 4), probe('pending', 1, 4, 1), probe('pending', 2, 0),
        ]);
        step('sync-and-capture-current-snapshot', {sync: true, capture: 'current'}, [
            probe('original', 1, 4, 1), probe('pending', 1, 4, 1),
            probe('current', 1, 4, 1), probe('current', 1, 7), probe('current', 2, 0),
        ]);
        step('replace-across-mapped-positions', {edit: {from: at - 1, to: at + 4, insert: 'Ω'}}, [
            probe('original', 1, 4), probe('original', 1, 4, 1),
            probe('pending', 1, 4, 1, 'TrackDel'),
            probe('current', 1, 7), probe('current', 1, 7, 1), probe('current', 1, 7, 1, 'TrackDel'),
            probe('current', 2, 0),
        ]);
        assert.equal(client.workspace.getFile(uri).version, 1);
    } finally {
        for (const mapping of mappings.values()) mapping.destroy();
        lsp.destroy();
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
