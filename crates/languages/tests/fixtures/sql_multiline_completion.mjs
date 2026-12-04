// From the repository root: node crates/languages/tests/fixtures/sql_multiline_completion.mjs <archive directory>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3);
const scratch = mkdtempSync(join(tmpdir(), 'sql-multiline-completion-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const sql = await load('@codemirror/lang-sql');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {EditorState, Text} = await load('@codemirror/state');
    for (const [dialect, open, close, lineBreak, stored] of [
        ['PostgreSQL', '"', '"', '\r\n', false],
        ['MySQL', '`', '`', '\r', false],
        ['MSSQL', '[', ']', '\r\n', false],
        ['PostgreSQL', '"', '"', '\r\n', true],
    ]) {
        const quoted = body => `${open}${body}${close}`;
        const alias = ending => quoted(`north${ending}🧪`);
        const schema = {
            'acct.items': ['item_id', 'In Stock'],
            'acct.orders': ['order_id'],
            // The pinned source keeps the outer delimiters on multiline names.
            [alias('\n')]: ['fallback'],
        };
        const ending = stored ? '\n' : '\r\n';
        let input = `-- 😀${ending}SELECT ${alias('\n')}.${quoted('i')}, stub FROM acct.items AS ${alias(lineBreak)}, ` +
            `acct.orders AS ${quoted('10')}, acct.items AS ${quoted('2')};${ending}SELECT ${alias(stored ? '\n' : lineBreak)}.i;`;
        // Text.of keeps CR as content even directly before a stored break.
        const initial = stored ? {lines: input.split('\n')} : {raw: input};
        const doc = stored ? Text.of(initial.lines) : input;
        const extensions = sql.sql({dialect: sql[dialect], schema}).extension;
        let state = EditorState.create({doc, extensions});
        const steps = [];
        const offsets = () => stored
            ? {byteAt: pos => Buffer.byteLength(input.slice(0, pos))}
            : projectedOffsets(input);
        for (const [before, after] of [[null, null], ['items', 'orders'], ['orders', 'items']]) {
            let edit;
            if (before) {
                const from = state.doc.toString().indexOf(`FROM acct.${before}`) + 'FROM acct.'.length;
                assert(from >= 'FROM acct.'.length);
                const to = from + before.length;
                const {byteAt} = offsets();
                edit = [byteAt(from), byteAt(to), after];
                const tr = state.update({changes: {from, to, insert: after}});
                input = stored ? tr.newDoc.toString() : projectInput(input, tr);
                state = tr.state;
            }
            const text = state.doc.toString(), {byteAt} = offsets();
            const queries = [text.indexOf('stub') + 4, text.indexOf(`.${quoted('i')}`) + 3, text.length - 1].map(pos => {
                const [source] = state.languageDataAt('autocomplete', pos);
                const result = source(new CompletionContext(state, pos, false));
                assert(result);
                return [byteAt(pos), byteAt(result.from), result.to == null ? null : byteAt(result.to),
                    result.options.map(({label, type, apply}) => [label, type, apply ?? null])];
            });
            steps.push({edit, queries});
        }
        console.log(JSON.stringify({dialect, ...initial, schema: Object.entries(schema), steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
