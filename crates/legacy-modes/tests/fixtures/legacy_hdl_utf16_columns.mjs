// Replay: node crates/legacy-modes/tests/fixtures/legacy_hdl_utf16_columns.mjs <archive directory>
// pinnedModules verifies all package archives against docs/codemirror-upstream.json.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname, join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'supply a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'legacy-hdl-columns.'));
try {
    const {install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const root = dirname(install('@codemirror/legacy-modes').path);
    const {StringStream} = await load('@codemirror/streamparser');
    const {EditorState} = await load('@codemirror/state');
    const {StreamLanguage, getIndentation, indentUnit} = await load('@codemirror/language');
    for (const [module, name] of [['verilog', 'verilog'], ['verilog', 'tlv'], ['vhdl', 'vhdl']]) {
        const {[name]: mode} = await import(pathToFileURL(join(root, 'mode', `${module}.js`)));
        const language = StreamLanguage.define(mode);
        const sv = name === 'tlv' ? '\\SV\r\n' : '';
        const comment = name === 'vhdl' ? '--' : '//';
        const edit = scalar => `\tf("${scalar}", g(1,\r\n2\r\n)\r\n);`;
        for (const [id, body, tabSize = 4, unit = 2] of [
            ['edit-bmp', edit('β')],
            ['edit-supplementary', edit('🧪')],
            ['tab-crosses-stop', 'f("🧪", \tg(1,\n2\n)\n);', 8, 3],
            ['tab-absorbs-width', 'f("🧪",\tg(1,\n2\n)\n);', 8, 3],
            ['aligned-square', 'f("🧪😺", data[1 +\n2\n]\n);'],
            ['aligned-brace', 'f("🧪", {(1)\n}\n);'],
            ['after-opener', 'f("🧪",\n2\n);'],
            ['unaligned', `\tf("🧪", g( ${comment} comment\n\n2\n)\n);`],
            ...(name === 'tlv' ? [['active-tlv', '\\TLV\n|pipe\n   @1\n      $data = (1 + 2);']] : []),
        ]) {
            const source = id === 'active-tlv' ? body : sv + body;
            const state = EditorState.create({doc: source, extensions: [
                language.extension, EditorState.tabSize.of(tabSize), indentUnit.of(' '.repeat(unit)),
            ]});
            const raw = mode.startState(unit);
            const indents = [], tokens = [];
            const lines = source.split(/(\r?\n)/);
            let from = 0;
            for (let i = 0; i < lines.length; i += 2) {
                const line = lines[i];
                const actual = getIndentation(state, state.doc.line(i / 2 + 1).from);
                assert.equal(actual, mode.indent(raw, line.trimStart(), {unit}), `${name}/${id} line ${i / 2 + 1}`);
                indents.push([from, actual]);
                const stream = new StringStream(line, tabSize, unit);
                if (!line) mode.blankLine?.(raw, unit);
                while (!stream.eol()) {
                    stream.start = stream.pos;
                    const style = mode.token(stream, raw) ?? null;
                    assert.ok(stream.pos > stream.start && stream.pos <= line.length, `${name}/${id}`);
                    const token = stream.current();
                    assert.equal(token, token.toWellFormed(), `${name}/${id}: token split a scalar`);
                    const start = from + Buffer.byteLength(line.slice(0, stream.start));
                    tokens.push([start, start + Buffer.byteLength(token), style]);
                }
                from += Buffer.byteLength(line) + (lines[i + 1]?.length ?? 0);
            }
            console.log(JSON.stringify({module, name, id, source, tabSize, unit, indents, tokens}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
