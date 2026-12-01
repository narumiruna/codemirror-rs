// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'yaml-explicit-separator.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, syntaxTree} = await load('@codemirror/language');

    function open(source, strict, separator) {
        // Native Text keeps LF and CRLF as existing breaks under any policy.
        // Pre-split for explicit policies so a lone CR remains line content.
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [yamlLanguage.configure({strict}),
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    }

    function nodes(tree, byteAt) {
        const rows = [];
        let depth = 0;
        tree.iterate({enter(node) { rows.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]); },
            leave() { depth--; }});
        return rows;
    }

    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const lines = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return [state, {nodes: nodes(tree, byteAt), lines}];
    }

    for (const [name, source, old] of [
        ['comment and pair', '# 😀\rfirst: 1\r\nroot:\n  visible: yes\r\n', 'visible'],
        ['flow sequence', 'root: [\r  "😀",\r\n  old\n]\r\n', 'old'],
        ['block literal', 'body: |\r  first 😀\r\n  old\r\nnext: true\n', 'old'],
        ['quoted value', 'list:\r\n  - "é\r  old 😀"\n  - final\r', 'old'],
    ]) {
        const from = source.indexOf(old), to = from + old.length, insert = 'changed';
        const byte = at => Buffer.byteLength(source.slice(0, at));
        const unit = at => source.slice(0, at).replace(/\r\n/g, '\n').length;
        const edit = [byte(from), byte(to), insert];
        const edited = source.slice(0, from) + insert + source.slice(to);
        const raw = nodes(yamlLanguage.parser.configure({strict: true}).parse(source), byte);
        for (const separator of [null, '\n', '\r\n', '||']) {
            let expected;
            for (const strict of [false, true]) {
                const [base, before] = capture(open(source, strict, separator), source);
                const transaction = base.update({changes: {from: unit(from), to: unit(to), insert}});
                const [, after] = capture(transaction.state, edited);
                assert.deepEqual(after, capture(open(edited, strict, separator), edited)[1]);
                assert(!before.nodes.some(([, , type]) => type === '⚠'));
                assert(!after.nodes.some(([, , type]) => type === '⚠'));
                if (strict) assert.deepEqual([before, after], expected);
                else expected = [before, after];
            }
            const [before, after] = expected;
            console.log(JSON.stringify({name, separator, source, edit, edited, raw, before, after}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
