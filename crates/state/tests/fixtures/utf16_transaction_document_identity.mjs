// node crates/state/tests/fixtures/utf16_transaction_document_identity.mjs <archive-root>
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-unit-document-identity.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {ChangeSet, EditorState, Text} = await load('@codemirror/state');
    // A pair, content LF and CR, a stored break, an empty line, and a lone low surrogate.
    const source = ['😀\n\r', '', '\udc00Z'];
    for (const [name, lines, wire] of [
        ['selection-only update', source, [8]],
        ['split unchanged sections', source, [1, 4, 3]],
        ['zero-width unchanged section', source, [1, 0, 7]],
        ['empty document', [''], []],
        ['split unchanged sections in an empty document', [''], [0, 0]],
        ['explicit zero-width replacement inside a pair', source, [1, [0], 7]],
        ['equal replacement of the low half of a pair', source, [1, [1, '\ude00'], 6]],
        ['content LF becomes a stored break', source, [2, [1, '', ''], 5]],
        ['deletion of an isolated low surrogate', source, [6, [1], 1]],
    ]) {
        const doc = Text.of(lines);
        const state = EditorState.create({doc});
        const changes = ChangeSet.fromJSON(wire);
        const head = Math.min(1, changes.newLength);
        const tr = state.update({changes, selection: {anchor: head}});
        const projected = tr.newDoc;
        console.log(JSON.stringify({name, source: JSON.stringify(lines), wire: JSON.stringify(wire), head,
            docChanged: tr.docChanged, reused: projected === doc,
            committedProjection: projected === tr.state.doc, result: JSON.stringify(projected.toJSON())}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
