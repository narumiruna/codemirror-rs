// Run with Node and a directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node cpp_indent_closed_by.mjs <archive directory>');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cpp-indent-closed-by.'));
try {
    const {load, pins} = pinnedModules(archives, scratch);
    // Fail before loading any package if an archive is missing. Do not download.
    for (const {name, version} of pins.values()) {
        assert(existsSync(join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`)), name);
    }
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {NodeProp} = await load('@lezer/common');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {getIndentation, IndentContext} = await load('@codemirror/language');
    const call = '// 🦀\r\nint f() {\r\n\tcall(  "😀",\r\t      2\r\n\t );\r\n}\r\n';
    const template = '// 🦀\r\nstd::pair<  int,\r\tlong\r\n > value;\r\n';
    const unfinished = call.slice(0, call.indexOf(');'));
    for (const [name, source, term, open, closers, line, expected] of [
        ['empty paren role', call, 13, '(', [], 5, [11, 11, 11]],
        ['different paren closer', call, 13, '(', [']'], 5, [11, 11, 11]],
        ['multiple paren closers', call, 13, '(', [']', ')'], 5, [8, 8, 11]],
        ['new template role', template, 33, '<', ['>'], 4, [9, 9, 12]],
        ['recovery marker closer', unfinished, 13, '(', ['⚠'], 5, [8, 8, 11]],
        ['explicit block strategy wins', call, 51, '{', [], 6, [0, 0, 2]],
    ]) {
        assert.equal(cppLanguage.parser.nodeSet.types[term].name, open);
        const configured = cppLanguage.configure({props: [NodeProp.closedBy.add(row =>
            row.id === term ? closers : undefined)]});
        const compartment = new Compartment();
        const stock = EditorState.create({doc: source, extensions: compartment.of(cppLanguage)});
        const changed = stock.update({effects: compartment.reconfigure(configured)}).state;
        const from = stock.doc.toString().indexOf('🦀');
        const insert = '橋橋';
        const tx = changed.update({changes: {from, to: from + 2, insert}});
        const editedSource = projectInput(source, tx);
        const restored = tx.state.update({effects: compartment.reconfigure(cppLanguage)}).state;
        const measure = (state, raw) => {
            const {byteAt} = projectedOffsets(raw);
            return [line - 1, line].map(n => {
                const pos = state.doc.line(n).from;
                const columns = [{}, {simulateBreak: pos}, {simulateBreak: pos, simulateDoubleBreak: true}]
                    .map(options => getIndentation(new IndentContext(state, options), pos));
                return {at: byteAt(pos), columns};
            });
        };
        const before = measure(stock, source);
        const configuredQueries = measure(changed, source);
        const edited = measure(tx.state, editedSource);
        const reset = measure(restored, editedSource);
        assert.deepEqual(configuredQueries[1].columns, expected, name);
        assert.deepEqual(edited.map(q => q.columns), configuredQueries.map(q => q.columns));
        assert.deepEqual(reset.map(q => q.columns), before.map(q => q.columns));
        const {byteAt} = projectedOffsets(source);
        console.log(JSON.stringify({name, source, term, closers, edit: [byteAt(from), byteAt(from + 2), insert],
            editedSource, before, configured: configuredQueries, edited, reset}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
