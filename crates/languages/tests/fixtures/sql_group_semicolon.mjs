// node sql_group_semicolon.mjs <archive-root> > sql_group_semicolon.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-sql-group-semi.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {StandardSQL, MySQL} = await load('@codemirror/lang-sql');
    const {EditorState} = await load('@codemirror/state');
    for (const [dialect, language, source, group] of [
        ['standard', StandardSQL, 'SELECT {1; 2};\nSELECT 3;', 'Braces'],
        ['standard', StandardSQL, 'SELECT [1; 2];\nSELECT 3;', 'Brackets'],
        ['standard', StandardSQL, 'SELECT ({1; 2});\nSELECT 3;', 'Braces'],
        ['mysql', MySQL, 'SELECT `名`, {1;\r\n 2};\r\nSELECT 3;', 'Braces'],
        ['standard', StandardSQL, 'SELECT (1; 2);\nSELECT 3;', 'Parens'],
    ]) {
        const state = EditorState.create({doc: source});
        const {byteAt} = projectedOffsets(source);
        const tree = language.language.parser.parse(state.doc.toString());
        const nodes = [];
        let depth = 0, errors = 0;
        tree.iterate({enter(node) {
            nodes.push([depth++, node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) {
                ++errors;
                assert.equal(node.node.parent.name, group);
                assert.equal(state.doc.sliceString(node.from, node.to), ';');
            }
        }, leave() { --depth; }});
        assert.equal(errors, 1);
        assert.equal(tree.topNode.getChildren('Statement').length, 2);
        console.log(JSON.stringify({dialect, source, group, nodes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
