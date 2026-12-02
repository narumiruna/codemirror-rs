// Replay with Node 22.14+ and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'rust_java_explicit_text_lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {EditorState, Text} = await load('@codemirror/state');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const props = [styleTags({LineComment: tags.docComment})];
    const {EditorView, Direction} = await load('@codemirror/view');
    const {bidiIsolates, foldable, forceParsing, getIndentation, syntaxTree} = await load('@codemirror/language');
    const isolation = bidiIsolates({alwaysIsolate: true});
    const [plugin] = isolation;
    const byteOffset = (text, pos) => Buffer.byteLength(text.slice(0, pos));

    function capture(state, allowError = false) {
        const text = state.doc.toString();
        const byteAt = pos => byteOffset(text, pos);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, state.doc.length);
        const nodes = [], lines = [];
        let depth = 0;
        tree.iterate({
            enter(n) {
                assert(allowError || !n.type.isError, `unexpected error at ${n.from} in ${JSON.stringify(text)}`);
                nodes.push([depth++, n.type.id, n.name, byteAt(n.from), byteAt(n.to)]);
            },
            leave() { depth--; },
        });
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to, text} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), text, getIndentation(state, from),
                fold ? [byteAt(fold.from), byteAt(fold.to)] : null,
                text.endsWith('\r') ? getIndentation(state, to) : null]);
        }
        const marksView = {...view, textDirection: Direction.LTR, visibleRanges: [{from: 0, to: state.doc.length}],
            plugin: key => key === plugin ? value : null};
        const value = plugin.create(marksView);
        const [markSource] = state.facet(EditorView.bidiIsolatedRanges);
        const marks = [];
        for (const cursor = markSource(marksView).iter(); cursor.value; cursor.next()) {
            assert.equal(cursor.value.spec.bidiIsolate, null);
            marks.push([byteAt(cursor.from), byteAt(cursor.to)]);
        }
        const paint = [];
        highlightTree(tree, {style: input => input.includes(tags.docComment) ? 'docComment' : null},
            (from, to) => paint.push([byteAt(from), byteAt(to)]));
        assert.equal(nodes.some(([, term]) => term === 0), allowError);
        return [state, {text, nodes, lines, marks, paint}];
    }

    for (const [name, top, doc, match, cut, replacement, broken = false] of [
        ['rust separator after CR', 'SourceFile', 'fn before() {}||// 😀\r||fn run() {||  return;||}||', '\r', 1, ' trailing'],
        ['rust LF, CRLF and CR as content', 'SourceFile',
            ['fn run() {', '  // 😀\r  let hidden = 1;', '  let values = [\r\n    1,', '    2,', '  ];\n}', ''], '2,', 0, '3,'],
        ['rust unfinished comment fold', 'SourceFile', ['/* lead', '  😀 tail\r', ''], 'tail', 4, ' */', true],
        ['java separator after CR', 'Program', 'class Seed {}||// 😀\r||class Run {||  int shown;||}||', '\r', 1, ' trailing'],
        ['java LF, CRLF and CR as content', 'ClassContent',
            ['int seed;', '// 😀\rint hidden;', 'void run() {', '  call(\r\n    1,', '    2);\n}', ''], '2);', 0, '3);'],
    ]) {
        const policy = typeof doc === 'string' ? [EditorState.lineSeparator.of('||')] : [];
        const input = typeof doc === 'string' ? doc : Text.of(doc);
        const language = top === 'SourceFile' ? rustLanguage : javaLanguage;
        let expected;
        for (const strict of broken ? [false] : [false, true]) {
            const extensions = [...policy, language.configure({top, strict, props}), isolation];
            const [base, before] = capture(EditorState.create({doc: input, extensions}), broken);
            const from = before.text.indexOf(match) + cut, to = before.text.indexOf(match) + match.length;
            assert(from >= 0 && to >= from);
            const tr = base.update({changes: {from, to, insert: replacement}});
            const [, after] = capture(tr.state);
            assert.deepEqual(after, capture(EditorState.create({doc: tr.newDoc, extensions}))[1]);
            const edit = [byteOffset(before.text, from), byteOffset(before.text, to), replacement];
            const row = {name, top, doc, broken, edit, before, after};
            if (strict) assert.deepEqual(row, expected);
            else expected = row;
        }
        console.log(JSON.stringify(expected));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
