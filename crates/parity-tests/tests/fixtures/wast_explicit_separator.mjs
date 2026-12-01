// Run with Node and the local npm archive directory. The loader verifies SHA-512 pins.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'wast-explicit-separator.'));
const path = process.env.PATH;
try {
    symlinkSync('/usr/bin/tar', join(root, 'tar'));
    symlinkSync('/usr/bin/gzip', join(root, 'gzip'));
    process.env.PATH = root; // Disable the loader's download fallback.
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, syntaxTree} = await load('@codemirror/language');
    const strictParser = wastLanguage.parser.configure({strict: true});
    const cases = [
        ['mixed CR and CRLF inside a comment', null, '(module ;; 😀\r i32.const 0\r\n  (func)\r\n)', 'i32.const 0', 'i32.const 12'],
        ['CR is comment content before CRLF', '\r\n', '(module ;; 😀\r i32.const 0\r\n  (func)\r\n)', 'i32.const 0', ') )'],
        ['CR is comment content before LF', '\n', '(module ;; 猫\r i32.const 0\n  (func)\n)', 'i32.const 0', ';; 🦀'],
        ['CR is comment content at EOF', '\n', '(module) ;; 😀\r i32.const 0', 'i32.const 0', '"'],
        ['app reference line after a default CR break', null, '\t(module\r  (func\r\n    0\r\n  )\r\n)', '0', '12'],
        ['app reference line after a content CR', '\r\n', '\t(module\r  (func\r\n    0\r\n  )\r\n)', '0', '12'],
    ];

    function measure(state, source) {
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        const nodes = [];
        const tree = syntaxTree(state);
        assert.equal(tree.toString(), strictParser.parse(state.doc.toString()).toString());
        tree.iterate({enter(node) { nodes.push([node.name, byteAt(node.from), byteAt(node.to)]); }});
        const lines = Array.from({length: state.doc.lines}, (_, index) => {
            const line = state.doc.line(index + 1);
            const range = foldable(state, line.from, line.to);
            return [byteAt(line.from), byteAt(line.to), getIndentation(state, line.from),
                range ? [byteAt(range.from), byteAt(range.to)] : null];
        });
        return {source, nodes, lines};
    }
    for (const [name, separator, source, remove, insert] of cases) {
        const extensions = [wastLanguage, separator == null ? [] : EditorState.lineSeparator.of(separator)];
        const create = doc => EditorState.create({doc, extensions});
        const state = create(source);
        const before = measure(state, source);
        const start = source.indexOf(remove);
        const prefix = source.slice(0, start);
        const at = projectedOffsets(prefix).units;
        const next = state.update({changes: {from: at, to: at + remove.length, insert}}).state;
        const afterSource = prefix + insert + source.slice(start + remove.length);
        const after = measure(next, afterSource);
        assert.deepEqual(after, measure(create(afterSource), afterSource));
        const from = Buffer.byteLength(prefix);
        console.log(JSON.stringify({name, separator, before, change: [from, from + remove.length, insert], after}));
    }
} finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
    rmSync(root, {recursive: true, force: true});
}
