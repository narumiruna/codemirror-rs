// From the repository root: node crates/languages/tests/fixtures/sql_line_comments.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'sql-line-comments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const sql = await load('@codemirror/lang-sql');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const columns = ['usr_id', 'user name'];
    const schema = {users: columns, acct: {users: columns}};
    const ddl = (eol) => `CREATE TABLE acct.users (usr_id inte§ger);${eol}-- 資料😀§${eol}SELECT u.us§ FROM acct.users AS u;`;
    for (const [name, dialect, marked] of [
        ['standard-lf', 'StandardSQL', ddl('\n')],
        ['standard-cr', 'StandardSQL', ddl('\r')],
        ['mysql-mixed', 'MySQL', 'SELECT `u`.`us§` # 資料😀§\r\nFROM `users` AS `u`;\rSELECT 1--no;\n-- ok\rSELECT `users`.us§;'],
        ['cassandra-slash', 'Cassandra', '// note😀\u2028 continuation§\rSELECT users.us§;\r\n// tail§'],
        ['standard-incomplete-ddl', 'StandardSQL', '-- note😀\rSELECT u.us§ FROM users u;\rCREATE TABLE users ('],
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
        let pos = 0;
        const probes = parts.slice(0, -1).map(part => {
            pos += projectedOffsets(part).units;
            const context = new CompletionContext(state, pos, false);
            const [completeSchema, completeKeywords] = state.languageDataAt('autocomplete', pos);
            const names = completeSchema(context), keywords = completeKeywords(context);
            const range = r => [byteAt(r.from), r.to == null ? null : byteAt(r.to)];
            return [byteAt(pos), names && [...range(names), names.options.map(o => [o.label, o.type, o.apply ?? null])],
                keywords && [...range(keywords), keywords.options.length]];
        });
        console.log(JSON.stringify({name, dialect, source, tree, probes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
