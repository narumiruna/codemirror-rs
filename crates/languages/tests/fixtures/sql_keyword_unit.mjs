// node sql_keyword_unit.mjs <offline npm archives>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide offline npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'sql-keyword-units.'));
const units = text => text.split('').map(unit => unit.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    for (const {name, version, tarball} of pins.values()) {
        const file = tarball?.split('/').at(-1) ?? `${name.split('/').at(-1)}-${version}.tgz`;
        assert(existsSync(join(archives, name.replace('/', '__'), file)));
    }
    const sql = await load('@codemirror/lang-sql');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {EditorState, Text} = await load('@codemirror/state');
    const dialects = ['StandardSQL', 'PostgreSQL', 'MySQL', 'MariaSQL', 'MSSQL', 'SQLite', 'Cassandra', 'PLSQL'];
    const spec = {keywords: '42 2 select custom true', types: 'decimal select', builtin: 'fn decimal'};
    const builder = (label, type) => ({label: `\ud800-${label}`, type, boost: 4, apply: label});
    function snapshot(source, dialect, markedLines, explicit) {
        let pos, offset = 0;
        const lines = markedLines.map(line => {
            const mark = line.indexOf('|');
            if (mark >= 0) {
                assert.equal(pos, undefined);
                pos = offset + mark;
                line = line.slice(0, mark) + line.slice(mark + 1);
            }
            offset += line.length + 1;
            return line;
        });
        assert.notEqual(pos, undefined);
        const state = EditorState.create({doc: Text.of(lines), extensions: dialect.language});
        const result = source(new CompletionContext(state, pos, explicit));
        let valid = null;
        if (result?.validFor) valid = new RegExp(`^(?:${result.validFor.source})$`, result.validFor.flags);
        return {lines: lines.map(units), pos, explicit,
            result: result ? [result.from, result.to ?? null, result.filter !== false,
                ['', 'a_1', 'a b', '\ud800-', '\ud800-se', '\udc00'].map(value => valid.test(value))] : null};
    }
    for (const [i, name] of [...dialects, 'custom'].entries()) {
        const dialect = name === 'custom' ? sql.SQLDialect.define(spec) : sql[name];
        const custom = name === 'custom';
        const upper = i % 2 === 0;
        const source = sql.keywordCompletionSource(dialect, upper, custom ? builder : undefined);
        const seed = EditorState.create({doc: Text.of(['']), extensions: dialect.language});
        const list = source(new CompletionContext(seed, 0, true));
        const options = list.options.map(o => [units(o.label), o.type, o.boost, o.apply == null ? null : units(o.apply)]);
        const probes = [
            [['sele|'], false], [['select |'], false], [['select |'], true],
            [["select 'x😀\ud800|y';"], true], [['-- a\r\ud800 x|'], true],
            [['/* a😀| */ select 1;'], true], [['select table.|'], true],
            [['select table.t|'], false], [['select "name|"'], true],
            [['-- lone CR in content\r', 'se|'], false],
            [['a\ud83d|\ude00x'], true], [['\ud800-SE|'], false],
            [['select x;','se|'], true],
        ].map(([lines, explicit]) => snapshot(source, dialect, lines, explicit));
        console.log(JSON.stringify({name, upper, options, probes}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
