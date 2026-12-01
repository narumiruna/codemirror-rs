// From the repository root: node crates/parity-tests/tests/fixtures/sql_group_closer.mjs <archive directory>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const archives = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), 'sql-group-closer-'));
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

    function observe(state, source, cursor, expectedError) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        const tree = [];
        const errors = [];
        function visit(node, depth) {
            tree.push([depth, node.name, byteAt(node.from), byteAt(node.to)]);
            if (node.type.isError) errors.push([node.from, node.to, node.firstChild?.name, node.parent.name]);
            for (let child = node.firstChild; child; child = child.nextSibling) visit(child, depth + 1);
        }
        visit(syntaxTree(state).topNode, 0);
        assert.deepEqual(errors, expectedError);
        const lines = Array.from({length: state.doc.lines}, (_, index) => {
            const {from, to} = state.doc.line(index + 1);
            const fold = foldable(state, from, to);
            return [getIndentation(state, from), fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
        });
        const [complete] = state.languageDataAt('autocomplete', cursor);
        const result = complete(new CompletionContext(state, cursor, false));
        assert.ok(result?.options.some(({label, type}) => type === 'property' && (label === 'id' || label === '`id`')));
        return {tree, lines, completion: [byteAt(result.from), result.to == null ? null : byteAt(result.to),
            result.options.map(({label, type, apply}) => [label, type, apply ?? null])]};
    }

    const schema = {users: ['id', 'full name']};
    for (const [name, dialect, marked, closer, group] of [
        ['early-bracket', 'StandardSQL', 'SELECT [(u.i§¦ + 2) + 3]\nFROM users u;\nSELECT 9;', ']', 'Parens'],
        ['wrong-closer-in-where', 'StandardSQL', 'SELECT u.i\nFROM users u\nWHERE (u.i§¦ + 2) > 5;\nSELECT 9;', ']', 'Parens'],
        ['early-parenthesis', 'StandardSQL', 'SELECT ({u.i§¦ + 2} + 3)\nFROM users u;', ')', 'Braces'],
        ['postgres-dollar-string', 'PostgreSQL', 'SELECT [($$🦀$$ || u.i§¦ + 2) + 3]\r\nFROM users u;\r\nSELECT 9;', ']', 'Parens'],
        ['mysql-backtick-alias', 'MySQL', '/* 資料😀 */\r\nSELECT {(`u`.`i§`¦ + 2) + 3} # comment\r\nFROM `users` AS `u`;\r\nSELECT 9;', '}', 'Parens'],
        ['sqlite-early-brace', 'SQLite', 'SELECT {[u.i§¦ + 2] + 3}\nFROM users u;', '}', 'Brackets'],
    ]) {
        const [prefix, throughCursor, suffix] = marked.split(/[§¦]/);
        const cursor = projectedOffsets(prefix).units;
        const head = prefix + throughCursor;
        const at = projectedOffsets(head).units;
        const beforeSource = head + suffix;
        const extensions = sql.sql({dialect: sql[dialect], schema}).extension;
        const original = EditorState.create({doc: beforeSource, extensions});
        const before = observe(original, beforeSource, cursor, []);
        const edit = original.update({changes: {from: at, insert: closer}});
        const afterSource = projectInput(beforeSource, edit);
        const error = [[at, at + 1, closer, group]];
        const after = observe(edit.state, afterSource, cursor, error);
        const fresh = EditorState.create({doc: afterSource, extensions});
        assert.deepEqual(observe(fresh, afterSource, cursor, error), after);
        const repair = edit.state.update({changes: {from: at, to: at + 1}});
        assert.equal(projectInput(afterSource, repair), beforeSource);
        assert.deepEqual(observe(repair.state, beforeSource, cursor, []), before);
        console.log(JSON.stringify({name, dialect, beforeSource, closer, editAt: Buffer.byteLength(head),
            cursor: Buffer.byteLength(prefix), before, after}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
