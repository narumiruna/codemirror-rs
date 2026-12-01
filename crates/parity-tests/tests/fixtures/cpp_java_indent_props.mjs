// node cpp_java_indent_props.mjs <archive-root> > cpp_java_indent_props.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cpp-java-indent-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentNodeProp, indentUnit} = await load('@codemirror/language');
    const body = 'int f(int x) {\r\n  if (x)\r\n    use(\r\n      "😀木");\r  else\r\n    use(x);\r\n  return x;\r\n}';
    const rows = language => language.parser.nodeSet.types.filter(row => row.prop(indentNodeProp)).map(row => [row.id, row.name]);
    const emit = data => console.log(JSON.stringify(data));
    emit({kind: 'rows', cpp: rows(cppLanguage), java: rows(javaLanguage)});
    for (const [languageName, base, block] of [
        ['cpp', cppLanguage, 'CompoundStatement'],
        ['program', javaLanguage, 'Block'],
        ['class', javaLanguage.configure({top: 'ClassContent'}), 'Block'],
    ]) {
        const configured = base.configure({props: [indentNodeProp.add({
            IfStatement(cx) {
                assert.equal(cx.state.sliceDoc(cx.node.from, cx.node.from + 2), 'if');
                return (cx.continue() ?? 0) + 3;
            },
            [block](cx) { return cx.baseIndent + 7; },
        })]});
        const removed = base.configure({props: [indentNodeProp.add(row =>
            row.name === block || row.name === 'ExpressionStatement' ? null : undefined)]});
        const source = languageName === 'program' ? `class A {\r\n${body.replace(/(^|\r\n|\r)/g, '$1  ')}\r\n}` : body;
        for (const [mode, raw, language] of [
            ['stock', source, base], ['configured', source, configured], ['remove', source, removed],
            ['markdown', '> ```lang\r\n> ' + source.replace(/\r\n|\r/g, newline => newline + '> ') + '\r\n> ```',
                markdown({codeLanguages: name => name === 'lang' ? configured : null})],
        ]) {
            const state = EditorState.create({doc: raw, extensions: [language, indentUnit.of('  ')]});
            const from = state.doc.toString().indexOf('😀');
            const tx = state.update({changes: {from, to: from + 2, insert: '舟'}});
            const after = projectInput(raw, tx);
            const measurements = (state, text) => {
                const {byteAt} = projectedOffsets(text);
                const positions = Array.from({length: state.doc.lines}, (_, index) => state.doc.line(index + 1)).flatMap(line =>
                    line.text.startsWith('> ') ? [line.from, line.from + 2] : [line.from]);
                positions.push(state.doc.toString().indexOf('x)'), state.doc.toString().indexOf('"'));
                return positions.flatMap(pos => [false, true].map(sim => [byteAt(pos), sim,
                    getIndentation(new IndentContext(state, sim ? {simulateBreak: pos, simulateDoubleBreak: true} : {}), pos)]));
            };
            const {byteAt} = projectedOffsets(raw);
            emit({kind: 'probe', languageName, mode, source: raw, after, edit: [byteAt(from), byteAt(from + 2), '舟'],
                before: measurements(state, raw), next: measurements(tx.state, after)});
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
