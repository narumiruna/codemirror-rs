// Replay a missing name between the two leading dots of a table path.
// node crates/parity-tests/tests/fixtures/sql_missing_leading_name.mjs <npm-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the npm archive directory');
const root = mkdtempSync(join(realpathSync(tmpdir()), 'sql-missing-leading-name-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const sql = await load('@codemirror/lang-sql');
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const schema = {users: ['id', 'full name'], other: ['other_id']};

    for (const [name, dialect, sample, table, insert] of [
        ['SQL', 'StandardSQL', 'distinct, "x"', 'users', '..'],
        ['PostgreSQL', 'PostgreSQL', '$tag$😀$tag$', '"users"', '. /* 字😀 */ .'],
        ['MySQL', 'MySQL', 'longblob, 0b010, "x"', '`users`', '..'],
        ['MariaDB SQL', 'MariaSQL', 'groupby_concat, `x`', '`users`', '. .'],
        ['MS SQL', 'MSSQL', 'top, [a b]', '[users]', '..'],
        ['SQLite', 'SQLite', 'pragma, ?123', '`users`', '. ./* 字😀 */ '],
        ['CQL', 'Cassandra', 'frozen, Infinity', '"users"', '..'],
        ['PLSQL', 'PLSQL', "rownum, q'[x]'", 'users', '..'],
    ]) {
        const bundle = await languages.find(language => language.name === name).load();
        assert.equal(bundle.language, sql[dialect].language);
        const [schemaSupport] = sql.sql({dialect: sql[dialect], schema}).support;
        const extensions = [schemaSupport, bundle.extension];
        const beforeSource = `-- 字😀\r\nSELECT ${sample}, u.i\r\nFROM ${table} AS u;\r\nSELECT u.o FROM other u;`;
        const state = EditorState.create({doc: beforeSource, extensions});
        const text = state.doc.toString();
        const from = text.indexOf('FROM ') + 5;
        const cursors = [text.indexOf('u.i') + 3, text.indexOf('u.o') + 3];
        const select = text.indexOf('users') + 2;

        function snapshot(state, source, cursors, select, expectedError) {
            const {byteAt, units} = projectedOffsets(source);
            assert.equal(state.doc.length, units);
            const tree = [], errors = [];
            function visit(node, depth) {
                tree.push([depth, node.name, byteAt(node.from), byteAt(node.to)]);
                if (node.type.isError) errors.push([node.from, node.to, node.parent.name]);
                for (let child = node.firstChild; child; child = child.nextSibling) visit(child, depth + 1);
            }
            visit(syntaxTree(state).topNode, 0);
            assert.deepEqual(errors, expectedError == null ? [] : [[expectedError, expectedError, 'CompositeIdentifier']], name);

            const completions = cursors.map(pos => {
                const sources = state.languageDataAt('autocomplete', pos);
                assert.equal(sources.length, 2);
                const query = new CompletionContext(state, pos, false);
                const result = sources[0](query);
                const keywords = sources[1](query);
                assert(keywords?.options.some(option => option.label === 'select' && option.boost === -1));
                return [byteAt(result.from), result.to == null ? null : byteAt(result.to),
                    result.options.map(({label, type, apply}) => [label, type, apply ?? null])];
            });
            assert.deepEqual(completions.map(result => result[2][0][0]), ['id', 'other_id']);

            let selected = state.update({selection: {anchor: select}}).state;
            const expansions = [];
            const target = {get state() { return selected; }, dispatch(tr) { selected = tr.state; }};
            while (selectParentSyntax(target)) {
                const {from, to} = selected.selection.main;
                expansions.push([byteAt(from), byteAt(to)]);
            }
            return {tree, completions, expansions};
        }

        const before = snapshot(state, beforeSource, cursors, select);
        const edit = state.update({changes: {from, insert}});
        const afterSource = projectInput(beforeSource, edit);
        const afterCursors = cursors.map(pos => edit.changes.mapPos(pos));
        const afterSelect = edit.changes.mapPos(select);
        const error = from + insert.lastIndexOf('.');
        const after = snapshot(edit.state, afterSource, afterCursors, afterSelect, error);
        const fresh = EditorState.create({doc: afterSource, extensions});
        assert.deepEqual(snapshot(fresh, afterSource, afterCursors, afterSelect, error), after, name);
        const repair = edit.state.update({changes: {from, to: from + insert.length}});
        assert.equal(projectInput(afterSource, repair), beforeSource, name);
        assert.deepEqual(snapshot(repair.state, beforeSource, cursors, select), before, name);
        const {byteAt} = projectedOffsets(beforeSource);
        console.log(JSON.stringify({name, dialect, beforeSource, editAt: byteAt(from), insert,
            cursors: cursors.map(byteAt), select: byteAt(select), before, after}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
