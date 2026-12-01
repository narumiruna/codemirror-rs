// Run with Node 22.14 or later and a directory of SHA-512-pinned npm archives.
// JSONL goes to stdout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'cm-python-editor-lines.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), scratch);
    const {python} = await load('@codemirror/lang-python');
    const {foldable, getIndentation, indentUnit, syntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    for (const name of installed.keys()) {
        const {version, integrity} = pins.get(name);
        console.error(`${name} ${version}: verified ${integrity}`);
    }

    const create = doc => EditorState.create({
        doc, extensions: [python(), indentUnit.of('    '), EditorState.tabSize.of(4)],
    });
    function snapshot(state, source) {
        assert.equal(state.doc.toString(), source.replace(/\r\n?/g, '\n'));
        const {units, byteAt} = projectedOffsets(source);
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        tree.iterate({enter(node) { assert(!node.type.isError); }});
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return [byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null];
        });
    }
    const lines = [
        '# 🐍',
        'def café():',
        '\tcall(first,',
        '\t     second)',
        '\ttext = """head',
        '\t  inside"""',
        '\tlabel = f"""head {first}',
        '\t  {second}"""',
        '\treturn text',
        'tail = café()',
        '',
    ];
    function start(name, source) {
        const state = create(source);
        console.log(JSON.stringify({name, source, lines: snapshot(state, source)}));
        return state;
    }
    start('LF control', lines.join('\n'));
    start('CRLF control', lines.join('\r\n'));
    start('lone CR', lines.join('\r'));

    let source = lines.map((line, i) => line + (i === lines.length - 1 ? '' : ['\r\n', '\n', '\r'][i % 3])).join('');
    let state = start('mixed line endings', source);
    function edit(name, needle, insert) {
        const doc = state.doc.toString();
        const from = doc.indexOf(needle);
        assert(from >= 0 && doc.indexOf(needle, from + 1) < 0, needle);
        const to = from + needle.length;
        const {byteAt} = projectedOffsets(source);
        const change = [byteAt(from), byteAt(to), insert];
        const bytes = Buffer.from(source);
        source = Buffer.concat([bytes.subarray(0, change[0]), Buffer.from(insert), bytes.subarray(change[1])]).toString();
        state = state.update({changes: {from, to, insert}}).state;
        const lines = snapshot(state, source);
        assert.deepEqual(lines, snapshot(create(source), source));
        console.log(JSON.stringify({name, change, lines}));
    }
    edit('change alignment beside lone CR', '(first,', '(  first,');
    edit('replace lone CR with CRLF', '(  first,\n', '(  first,\r\n');
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
