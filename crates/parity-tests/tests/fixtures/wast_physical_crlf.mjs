// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of pinned archives');
const root = mkdtempSync(join(tmpdir(), 'wast-physical-crlf.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    function offsets(source, literal) {
        if (!literal) return projectedOffsets(source);
        const bytes = [0];
        let end = 0;
        for (const scalar of source) {
            if (scalar.length === 2) bytes.push(null);
            bytes.push(end += Buffer.byteLength(scalar));
        }
        return {units: bytes.length - 1, byteAt(unit) {
            assert(Number.isSafeInteger(bytes[unit]));
            return bytes[unit];
        }};
    }
    function measure(state, source, separator) {
        const {units, byteAt} = offsets(source, separator === '\n');
        assert.equal(state.doc.length, units);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5_000));
        const tree = syntaxTree(view.state), nodes = [], comments = [];
        tree.iterate({enter(node) { nodes.push([node.name, byteAt(node.from), byteAt(node.to)]); }});
        highlightTree(tree, {style: styles => styles.includes(tags.lineComment) ? 'lineComment' : null},
            (from, to) => comments.push([byteAt(from), byteAt(to)]));
        assert(!nodes.some(([kind]) => kind === '⚠'));
        return {nodes, comments};
    }
    const cases = [
        ['line comment before a function', '(module ;; 舟😀\r\n  (func)\r\n)'],
        ['string and comment with physical CRLF', '(module (data "a\r\nb") ;; 舟😀\r\n (memory 1)\r\n )'],
        ['lone CR before physical CRLF', '(module ;; 舟😀\r (func)\r\n (memory 1)\r\n)'],
    ];
    for (const [name, source] of cases) for (const separator of [null, '\n', '\r\n', '||']) {
        const doc = separator === '||' ? Text.of(source.split(/\r?\n/)) : source;
        const create = strict => EditorState.create({doc, extensions: [wastLanguage.configure({strict}),
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        const at = source.indexOf('舟');
        const unit = offsets(source.slice(0, at), separator === '\n').units;
        const from = Buffer.byteLength(source.slice(0, at));
        const replacement = '猫字';
        const edit = [from, from + Buffer.byteLength('舟'), replacement];
        const edited = source.replace('舟', replacement);
        const capture = strict => {
            const state = create(strict);
            const before = measure(state, source, separator);
            const after = measure(state.update({changes: {from: unit, to: unit + 1, insert: replacement}}).state, edited, separator);
            return {before, after};
        };
        const result = capture(false);
        assert.deepEqual(capture(true), result);
        console.log(JSON.stringify({name, source, separator, edit, edited, ...result}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
