// node go_editor_services.mjs <archive-root> > go_editor_services.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'go-editor-services-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {goLanguage} = await load('@codemirror/lang-go');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const {IndentContext, bracketMatching, bracketMatchingHandle, foldable, foldNodeProp,
        getIndentation, indentNodeProp, indentUnit} = await load('@codemirror/language');
    const rows = prop => goLanguage.parser.nodeSet.types.filter(row => row.prop(prop)).map(row => [row.id, row.name]);
    const emit = value => console.log(JSON.stringify(value));
    emit({indent: rows(indentNodeProp), fold: rows(foldNodeProp)});
    const custom = goLanguage.configure({props: [
        indentNodeProp.add({
            IfStatement(cx) {
                assert.equal(cx.state.sliceDoc(cx.node.from, cx.node.from + 2), 'if');
                return (cx.continue() ?? 0) + 3;
            },
            Block: cx => cx.baseIndent + 7,
        }),
        foldNodeProp.add({Block(node, state) {
            assert.equal(state.sliceDoc(node.firstChild.from, node.firstChild.to), '{');
            return {from: node.firstChild.from, to: node.lastChild.from};
        }}),
        NodeProp.closedBy.add({'[': ['}']}),
        bracketMatchingHandle.add({')': node => node.parent}),
    ]});
    const removed = goLanguage.configure({props: [
        indentNodeProp.add(row => row.name === 'Block' || row.name === 'BlockComment' ? null : undefined),
        foldNodeProp.add(row => row.name === 'Block' ? null : undefined),
    ]});
    const body = 'package main\r\n\r\nfunc probe(flag bool) {\r\n  /* 😀舟\r\n     next */\r  if flag\r\n  {\r\n    a := []int{1, 2}\r\n    use(a[0])\r\n  }\r\n}\r\n';
    const quoted = '前\r\n\r\n> ```go-conf\r\n> ' + body.trimEnd().replace(/\r\n|\r/g, br => br + '> ') + '\r\n> ```';
    let hit;
    const matcher = bracketMatching({renderMatch(value) { hit = value; return []; }});
    const plugin = matcher.flat(Infinity).find(item => item instanceof ViewPlugin);
    for (const [mode, raw, language] of [
        ['stock', body, goLanguage], ['custom', body, custom], ['remove', body, removed],
        ['markdown', quoted, markdown({codeLanguages: name => name === 'go-conf' ? custom : null})],
    ]) {
        const state = EditorState.create({doc: raw, extensions: [language, indentUnit.of('  '), matcher]});
        const from = state.doc.toString().indexOf('😀');
        const tx = state.update({changes: {from, to: from + 2, insert: '新'}});
        const after = projectInput(raw, tx);
        const describe = (state, text) => {
            const {byteAt} = projectedOffsets(text);
            const s = state.doc.toString();
            const lines = Array.from({length: state.doc.lines}, (_, index) => state.doc.line(index + 1));
            const positions = lines.flatMap(line => line.text.startsWith('> ') ? [line.from, line.from + 2] : [line.from]);
            positions.push(s.indexOf('bool'), s.indexOf('[0]') + 1);
            const indent = positions.flatMap(pos => [false, true].map(sim => [byteAt(pos), sim,
                getIndentation(new IndentContext(state, sim ? {simulateBreak: pos, simulateDoubleBreak: true} : {}), pos)]));
            const folds = lines.map(line => {
                const range = foldable(state, line.from, line.to);
                return [byteAt(line.from), byteAt(line.to), range ? [byteAt(range.from), byteAt(range.to)] : null];
            });
            const brackets = [];
            for (let pos = s.indexOf('func probe'); pos < s.lastIndexOf('}') + 1; pos++) {
                if (!/[()\[\]{}]/.test(s[pos]) && !/[()\[\]{}]/.test(s[pos - 1])) continue;
                hit = null;
                plugin.create({state: state.update({selection: {anchor: pos}}).state});
                const span = value => value ? [byteAt(value.from), byteAt(value.to)] : null;
                brackets.push([byteAt(pos), hit ? [span(hit.start), span(hit.end), hit.matched] : null]);
            }
            return {indent, folds, brackets};
        };
        const {byteAt} = projectedOffsets(raw);
        emit({mode, source: raw, after, edit: [byteAt(from), byteAt(from + 2), '新'],
            before: describe(state, raw), next: describe(tx.state, after)});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
