// From the repository root: node crates/parity-tests/tests/fixtures/sql_qualified_closer.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'sql-qualified-closer-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const sql = await load('@codemirror/lang-sql');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const schema = {'app.items': ['name', 'full name'], items: ['single']};
    for (const [name, dialect, marked] of [
        ['bracket-explicit-alias', 'StandardSQL', 'SELECT u.na§ FROM app.items¦] AS u;\nSELECT 9;'],
        ['brace-implicit-alias', 'StandardSQL', 'SELECT i.na§\nFROM app.items¦} i;\nSELECT 9;'],
        ['mysql-quoted-alias', 'MySQL', 'SELECT `i`.`na§` # 資料😀\r\nFROM `app`.`items`¦) AS `i`;\rSELECT 9;'],
        ['mssql-bracket-quoted-alias', 'MSSQL', 'SELECT [i].[na§]\r\nFROM [app].[items]¦} [i];'],
        ['sqlite-between-name-parts', 'SQLite', 'SELECT i.na§ FROM app.¦]items i;'],
        ['unqualified-control', 'StandardSQL', 'SELECT i.na§ FROM items¦] i;'],
    ]) {
        const [before, fromCursor, after] = marked.split(/[§¦]/);
        const cursor = projectedOffsets(before).units;
        const edit = cursor + projectedOffsets(fromCursor).units;
        const broken = before + fromCursor + after;
        const fixed = before + fromCursor + after.slice(1);
        let state = EditorState.create({doc: fixed, extensions: sql.sql({dialect: sql[dialect], schema})});
        function snapshot(source) {
            const {byteAt, units} = projectedOffsets(source);
            assert.equal(state.doc.length, units);
            const tree = [];
            function visit(node, depth) {
                tree.push([depth, node.name, byteAt(node.from), byteAt(node.to)]);
                for (let child = node.firstChild; child; child = child.nextSibling) visit(child, depth + 1);
            }
            visit(syntaxTree(state).topNode, 0);
            const [complete] = state.languageDataAt('autocomplete', cursor);
            const result = complete(new CompletionContext(state, cursor, false));
            return {tree, result: result && [byteAt(result.from), result.to == null ? null : byteAt(result.to),
                result.options.map(o => [o.label, o.type, o.apply ?? null])]};
        }
        const repaired = snapshot(fixed);
        state = state.update({changes: {from: edit, insert: after[0]}}).state;
        const malformed = snapshot(broken);
        state = state.update({changes: {from: edit, to: edit + 1}}).state;
        assert.deepEqual(snapshot(fixed), repaired);
        console.log(JSON.stringify({name, dialect, broken, edit: Buffer.byteLength(before + fromCursor),
            cursor: Buffer.byteLength(before), malformed, repaired}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
