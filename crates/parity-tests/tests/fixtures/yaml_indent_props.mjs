// node yaml_indent_props.mjs <archive-root> > yaml_indent_props.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-yaml-indent.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {IndentContext, getIndentation, indentNodeProp, indentUnit} = await load('@codemirror/language');
    const rows = yamlLanguage.parser.nodeSet.types.filter(row => row.prop(indentNodeProp)).map(row => [row.id, row.name]);
    console.log(JSON.stringify({kind: 'rows', rows}));
    const configured = yamlLanguage.configure({props: [indentNodeProp.add({
        FlowSequence(cx) {
            assert.equal(cx.state.doc.sliceString(cx.node.from, cx.node.from + 1), '[');
            return (cx.continue() ?? 0) + 5;
        },
        Stream(cx) { return cx.lineIndent(cx.node.from) + 11; },
    })]});
    const reduced = yamlLanguage.configure({props: [indentNodeProp.add(row => {
        if (row.name === 'FlowSequence') return null;
        if (row.name === 'FlowMapping') return () => null;
    })]});
    const input = 'seq: [one,\r\n  "😀",\r\n]\rmap: {\r\n  x: 1,\r\n}\r\ntail:\r\n  k: |\r\n    text';
    for (const [mode, source, language] of [
        ['stock', input, yamlLanguage],
        ['configured', input, configured],
        ['remove', input, reduced],
        ['wrapper', '---\r\nfront: yes\r\n---\r\n' + input, yamlFrontmatter({content: configured})],
        ['markdown', '😀 Heading\r\n\r\n```y\r\n' + input + '\r\n```', markdown({codeLanguages: name => name === 'y' ? configured : null})],
        ['quoted', '> ```\r\n> ' + input.replace(/\r\n|\r/g, breakText => breakText + '> ') + '\r\n> ```', markdown({defaultCodeLanguage: configured})],
    ]) {
        const state = EditorState.create({doc: source, extensions: [language, indentUnit.of('  ')]});
        const from = state.doc.toString().indexOf('"😀"') + 1;
        const edit = state.update({changes: {from, to: from + 2, insert: '新'}});
        const after = projectInput(source, edit);
        const queries = (state, raw) => {
            const {byteAt} = projectedOffsets(raw);
            const positions = Array.from({length: state.doc.lines}, (_, index) => state.doc.line(index + 1)).flatMap(line =>
                line.text.startsWith('> ') ? [line.from, line.from + 2] : [line.from]);
            positions.push(state.doc.toString().indexOf('one'), state.doc.toString().indexOf('1,'));
            return positions.flatMap(position => [false, true].map(simulate => [byteAt(position), simulate,
                getIndentation(new IndentContext(state, simulate ? {simulateBreak: position, simulateDoubleBreak: true} : {}), position)]));
        };
        const {byteAt} = projectedOffsets(source);
        console.log(JSON.stringify({mode, source, after, edit: [byteAt(from), byteAt(from + 2), '新'], before: queries(state, source), next: queries(edit.state, after)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
