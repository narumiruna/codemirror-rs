// Replay the SQL tree and completion after an unknown character in or after a qualified name.
// node crates/parity-tests/tests/fixtures/sql_qualified_unknown.mjs <local archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archive directory');
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'sql-qualified-unknown-'));
try {
    const {load, pins} = pinnedModules(archives, root);
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing local archive: ${archive}`);
    }
    const sql = await load('@codemirror/lang-sql');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree, foldable, getIndentation} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const schema = {'app.users': ['id', 'full name'], 'catalog.app.users': ['catalog_id'],
        users: ['wrong_id'], other: ['other_id']};

    function snapshot(state, source, cursors, expectedError) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        const tree = [], errors = [];
        function visit(node, depth) {
            tree.push([depth, node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) errors.push([node.from, node.to, node.firstChild?.name, node.parent.name]);
            for (let child = node.firstChild; child; child = child.nextSibling) visit(child, depth + 1);
        }
        visit(syntaxTree(state).topNode, 0);
        assert.deepEqual(errors, expectedError ? [expectedError] : []);
        const lines = Array.from({length: state.doc.lines}, (_, index) => {
            const {from, to} = state.doc.line(index + 1);
            const fold = foldable(state, from, to);
            return [getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
        });
        const completion = cursors.map(pos => {
            const [complete] = state.languageDataAt('autocomplete', pos);
            const result = complete(new CompletionContext(state, pos, false));
            assert(result);
            return [byteAt(result.from), result.to == null ? null : byteAt(result.to),
                result.options.map(({label, type, apply}) => [label, type, apply ?? null])];
        });
        return {tree, lines, completion};
    }

    const custom = sql.SQLDialect.define({operatorChars: ''});
    const tail = 'SELECT u.o¦ FROM other u;';
    for (const [name, dialect, marked, insert, label] of [
        ['underscore-before-identifier', 'StandardSQL', `SELECT u.i¦\nFROM app.§users u;\n${tail}`, '_', 'id'],
        ['comment-after-skipped-character', 'StandardSQL', `SELECT u.i¦\nFROM app. §/* body */ users u;\n${tail}`, '_', 'id'],
        ['mysql-quoted-path', 'MySQL', `/* 資料 */\r\nSELECT \`u\`.\`i¦\`\r\nFROM \`app\`. § \`users\` AS \`u\`;\r\n${tail}`, '_', '`id`'],
        ['mssql-bracket-quoted-path', 'MSSQL', `SELECT [u].[i¦]\nFROM [app]. § [users] AS [u];\n${tail}`, '_', '[id]'],
        ['postgres-supplementary-scalar', 'PostgreSQL', `SELECT $$😀$$, u.i¦\r\nFROM app. § users u;\r\n${tail}`, '🦀', 'id'],
        ['custom-disabled-operator', 'custom', `SELECT u.i¦\nFROM app. § users u;\n${tail}`, '^', 'id'],
        ['before-dot-standard', 'StandardSQL', `SELECT u.i¦\nFROM app § .users u;\n${tail}`, '_', 'id'],
        ['before-dot-after-comment', 'StandardSQL', `SELECT u.i¦\nFROM app /* qualifier */ §.users u;\n${tail}`, '_', 'id'],
        ['before-dot-mysql-quoted', 'MySQL', `/* 資料 */\r\nSELECT \`u\`.\`i¦\`\r\nFROM \`app\`§.\`users\` AS \`u\`;\r\n${tail}`, '_', '`id`'],
        ['before-dot-mssql-comment', 'MSSQL', `SELECT [u].[i¦]\nFROM [app] § /* separator */ .[users] AS [u];\n${tail}`, '_', '[id]'],
        ['before-dot-postgres-second-separator', 'PostgreSQL', `SELECT $$😀$$, u.c¦\r\nFROM catalog.app §.users u;\r\n${tail}`, '🦀', 'catalog_id'],
        ['before-dot-custom-disabled-operator', 'custom', `SELECT u.i¦\nFROM app §.users u;\n${tail}`, '^', 'id'],
        ['after-path-bare-alias', 'StandardSQL', `SELECT u.i¦\nFROM app.users §u;\n${tail}`, '_', 'id'],
        ['after-path-mysql-quoted-alias', 'MySQL', `/* 資料😀 */\r\nSELECT \`u\`.\`i¦\`\r\nFROM \`app\`.\`users\` § AS \`u\`;\r\n${tail}`, '_', '`id`'],
        ['after-path-mssql-comment', 'MSSQL', `SELECT [u].[i¦]\nFROM [app] /* table */ .[users] § AS [u];\n${tail}`, '_', '[id]'],
        ['after-path-postgres-supplementary-scalar', 'PostgreSQL', `SELECT $$😀$$, u.c¦\r\nFROM catalog.app.users § u;\r\n${tail}`, '🦀', 'catalog_id'],
    ]) {
        const [head, rest] = marked.split('§');
        const beforeSource = (head + rest).replaceAll('¦', '');
        const editAt = projectedOffsets(head.replaceAll('¦', '')).units;
        const [first, middle] = (head + rest).split('¦');
        const cursors = [first, first + middle].map(prefix => projectedOffsets(prefix).units);
        const extensions = sql.sql({dialect: dialect === 'custom' ? custom : sql[dialect], schema}).extension;
        const original = EditorState.create({doc: beforeSource, extensions});
        const before = snapshot(original, beforeSource, cursors);
        const edit = original.update({changes: {from: editAt, insert}});
        const afterSource = projectInput(beforeSource, edit);
        const editedCursors = cursors.map(pos => edit.changes.mapPos(pos));
        const end = editAt + insert.length;
        const error = [editAt, end, undefined, 'CompositeIdentifier'];
        const after = snapshot(edit.state, afterSource, editedCursors, error);
        for (const result of [before, after]) {
            assert.deepEqual(result.completion.map(completion => completion[2][0][0]), [label, 'other_id'], name);
        }
        const fresh = EditorState.create({doc: afterSource, extensions});
        assert.deepEqual(snapshot(fresh, afterSource, editedCursors, error), after, name);
        const repair = edit.state.update({changes: {from: editAt, to: end}});
        assert.equal(projectInput(afterSource, repair), beforeSource, name);
        assert.deepEqual(snapshot(repair.state, beforeSource, cursors), before, name);
        const {byteAt} = projectedOffsets(beforeSource);
        console.log(JSON.stringify({name, dialect, beforeSource, insert, editAt: byteAt(editAt),
            cursors: cursors.map(byteAt), before, after}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
