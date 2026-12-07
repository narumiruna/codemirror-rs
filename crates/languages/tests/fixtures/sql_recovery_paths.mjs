// node sql_recovery_paths.mjs <pinned archive directory> > sql_recovery_paths.jsonl
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'sql-recovery-paths-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const sql = await load('@codemirror/lang-sql');
    const schema = {app: {users: ['id', 'full name']}, users: ['root_id'], other: ['other_id']};
    for (const [dialect, query, broken, fixed] of [
        ['StandardSQL', 'SELECT u.i FROM § AS u;', '..app.users', 'app.users'],
        ['PostgreSQL', 'SELECT u.i FROM § AS u;', '...users', 'users'],
        ['MySQL', 'SELECT u.i FROM § AS u;', 'app. /* 😀 */ ..`users`', 'app.`users`'],
        ['MSSQL', 'SELECT u.i FROM § AS u;', '.[app]..[users]', '[app].[users]'],
        ['StandardSQL', 'SELECT u.i FROM app.items§ AS u;', ']}', ''],
        ...['. _ _ users', '. __ users', '. _', ' _ _ .users', ' _ .', '.users _ _', '.users __', '. ( ( users', '. ('].map(path => ['StandardSQL', 'SELECT u.i\nFROM app§;', path, '.users']),
        ...['+ 1 FROM app. _ users', '** FROM app. _ users', 'FROM app. _ _ users', 'FROM app. _ users u WHERE (x;'].map(tail => ['StandardSQL', 'SELECT u. §;', tail, 'id FROM app.users u']),
        ...['(u.i;', '(u.i;]', '(u.;)', '(1; 2;)', '(u.i;)\nFROM users u; SELECT (2', '[(u.i]] + 2) + 3]', '(u.i] '].map(group => ['StandardSQL', 'SELECT §\r\nFROM users u;', group, '(u.i)']),
    ]) {
        const [prefix, suffix] = query.split('§');
        const sqlWith = text => `${prefix}${text}${suffix}\r\nSELECT t.o FROM other t;`;
        const initial = sqlWith(fixed), edited = sqlWith(broken);
        const pos = EditorState.create({doc: prefix}).doc.length;
        const make = doc => EditorState.create({doc, extensions: sql.sql({dialect: sql[dialect], schema})});
        function snapshot(state, source) {
            const {byteAt} = projectedOffsets(source);
            const nodes = [], probes = [];
            let depth = 0;
            syntaxTree(state).iterate({enter(n) { nodes.push([depth++, n.name, byteAt(n.from), byteAt(n.to)]); }, leave() { depth--; }});
            for (const match of state.doc.toString().matchAll(/\b[ut]\.[io]?/g)) {
                const at = match.index + match[0].length;
                const [complete] = state.languageDataAt('autocomplete', at);
                const result = complete(new CompletionContext(state, at, false));
                probes.push([byteAt(at), result && [byteAt(result.from), result.to == null ? null : byteAt(result.to), result.options.map(o => [o.label, o.type, o.apply ?? null])]]);
            }
            return {nodes, probes};
        }
        const state = make(initial);
        const changed = state.update({changes: {from: pos, to: pos + fixed.length, insert: broken}}).state;
        const after = snapshot(changed, edited);
        const before = snapshot(state, initial);
        const restored = changed.update({changes: {from: pos, to: pos + EditorState.create({doc: broken}).doc.length, insert: fixed}}).state;
        if (JSON.stringify(snapshot(restored, initial)) !== JSON.stringify(before) || JSON.stringify(snapshot(make(edited), edited)) !== JSON.stringify(after)) throw new Error(edited);
        console.log(JSON.stringify({dialect, initial, at: Buffer.byteLength(prefix), fixed, broken, before, after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
