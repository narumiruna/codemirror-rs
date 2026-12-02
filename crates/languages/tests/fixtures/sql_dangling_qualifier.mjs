// From the repository root: node crates/languages/tests/fixtures/sql_dangling_qualifier.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'sql-dangling-qualifier-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const sql = await load('@codemirror/lang-sql');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const schema = {app: {users: ['id', 'full name']}, users: ['wrong_id'], other: ['other_id']};

    for (const [name, dialect, marked] of [
        ['before-from', 'StandardSQL', 'SELECT u.§\nFROM app. _ users AS u;\nSELECT other.o§;'],
        ['comment-before-from', 'StandardSQL', 'SELECT u.§ /* 資料😀 */ fRoM app. ) "users" AS u;'],
        ['unknown-before-qualification', 'PostgreSQL', 'SELECT u.§ FROM app 🦀 .users u;'],
        ['mysql-wildcard', 'MySQL', 'SELECT `u`.§*\r\nFROM `app`. _ `users` AS `u`;\r\nSELECT other.o§;'],
        ['mssql-bracketed-wildcard', 'MSSQL', 'SELECT [u].§*\r\nFROM [app]. ) [users] AS [u];'],
        ['semicolon-in-closed-group', 'StandardSQL', 'SELECT u.§* FROM app.users u\nWHERE ([x; y]);\nSELECT other.o§;'],
    ]) {
        const parts = marked.split('§');
        const source = parts.join('');
        const {byteAt, units} = projectedOffsets(source);
        const state = EditorState.create({doc: source, extensions: sql.sql({dialect: sql[dialect], schema})});
        assert.equal(state.doc.length, units);
        const tree = [];
        function visit(node, depth) {
            tree.push([node.name, byteAt(node.from), byteAt(node.to), depth]);
            for (let child = node.firstChild; child; child = child.nextSibling) visit(child, depth + 1);
        }
        visit(syntaxTree(state).topNode, 0);
        const errors = tree.filter(([name]) => name === '⚠');
        assert.equal(errors.length, 2, name);
        assert.equal(errors[0][1], errors[0][2], name);
        assert.ok(errors[1][2] > errors[1][1], name);
        let pos = 0;
        const probes = parts.slice(0, -1).map(part => {
            pos += projectedOffsets(part).units;
            const [completeSchema] = state.languageDataAt('autocomplete', pos);
            const result = completeSchema(new CompletionContext(state, pos, false));
            assert.ok(result, name);
            return [byteAt(pos), byteAt(result.from), result.to == null ? null : byteAt(result.to),
                result.options.map(o => [o.label, o.type, o.apply ?? null])];
        });
        assert.deepEqual(probes[0][3].map(([label]) => label), ['id', 'full name'], name);
        console.log(JSON.stringify({name, dialect, source, tree, probes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
