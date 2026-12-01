// Replay with Node 22.14+ and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'java-explicit-separator.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, syntaxTree} = await load('@codemirror/language');

    function open(source, top, strict, separator) {
        // Native Text retains existing LF/CRLF breaks while explicit policies
        // keep lone CR in line content. Pre-split to mirror that input shape.
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [javaLanguage.configure({top, strict}),
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    }

    function rows(tree, byteAt) {
        const nodes = [];
        let depth = 0;
        tree.iterate({enter(n) { nodes.push([depth++, n.type.id, n.name, byteAt(n.from), byteAt(n.to)]); },
            leave() { depth--; }});
        return nodes;
    }

    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, units);
        const nodes = rows(tree, byteAt), lines = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return [state, {nodes, lines}];
    }

    for (const [name, top, source] of [
        ['root comment', 'Program', '// 😀\rclass Hidden {}\r\nclass Café {\n  int shown;\r\n}\n'],
        ['member comment', 'ClassContent', 'int seed;\r\n// 😀\rint Hidden;\nvoid run() {\r\n  call(\n    1);\r\n}\n'],
        ['block comment', 'ClassContent', 'void run() {\r\n  /* é\r   😀 comment\n   */\r\n  call();\n}\r'],
    ]) {
        const old = source.includes('Hidden') ? 'Hidden' : 'comment';
        const replacement = 'ExistingName';
        const from = source.indexOf(old), to = from + old.length;
        const byte = at => Buffer.byteLength(source.slice(0, at));
        const unit = at => source.slice(0, at).replace(/\r\n/g, '\n').length;
        const edit = [byte(from), byte(to), replacement];
        const edited = source.slice(0, from) + replacement + source.slice(to);
        const raw = rows(javaLanguage.parser.configure({top, strict: true}).parse(source), byte);
        for (const separator of [null, '\n', '\r\n', '||']) {
            let expected;
            for (const strict of [false, true]) {
                const [base, before] = capture(open(source, top, strict, separator), source);
                const tr = base.update({changes: {from: unit(from), to: unit(to), insert: replacement}});
                const [, after] = capture(tr.state, edited);
                assert.deepEqual(after, capture(open(edited, top, strict, separator), edited)[1]);
                assert(!before.nodes.some(([, , name]) => name === '⚠'));
                assert(!after.nodes.some(([, , name]) => name === '⚠'));
                if (strict) assert.deepEqual([before, after], expected);
                else {
                    expected = [before, after];
                    console.log(JSON.stringify({name, top, separator, source, edit, edited, raw, before, after}));
                }
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
