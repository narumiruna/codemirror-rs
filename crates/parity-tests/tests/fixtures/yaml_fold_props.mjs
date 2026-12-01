// node yaml_fold_props.mjs <archive-root> > yaml_fold_props.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-yaml-folds.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {foldNodeProp, foldable} = await load('@codemirror/language');
    const base = 'items: [\r\n  "😀",\r\n  other,\r\n]\r\nmap:\r\n  text: |\r\n    文\r\n  num: 9';
    const rows = yamlLanguage.parser.nodeSet.types.filter(row => row.prop(foldNodeProp)).map(row => [row.id, row.name]);
    console.log(JSON.stringify({kind: 'rows', rows}));
    const configured = yamlLanguage.configure({props: [
        foldNodeProp.add(row => row.name === 'Pair' ? null : undefined),
        foldNodeProp.add({FlowSequence(node, state) {
            assert.equal(state.sliceDoc(node.firstChild.from, node.firstChild.to), '[');
            return {from: node.firstChild.from, to: node.lastChild.from};
        }}),
    ]});
    const remove = yamlLanguage.configure({props: [
        foldNodeProp.add(row => ['Pair', 'Item', 'FlowSequence', 'BlockLiteral'].includes(row.name) ? null : undefined),
    ]});
    const sources = [
        ['stock', base, yamlLanguage],
        ['custom', base, configured],
        ['remove', base, remove],
        ['frontmatter', '---\r\ny: 1\r\n---\r\n' + base, yamlFrontmatter({content: configured})],
        ['markdown', '😀 Heading\r\n\r\n> ```yaml-conf\r\n> ' + base.replaceAll('\r\n', '\r\n> ') + '\r\n> ```', markdown({codeLanguages: label => label === 'yaml-conf' ? configured : null})],
    ];
    for (const [mode, raw, extension] of sources) {
        const initial = EditorState.create({doc: raw, extensions: [extension]});
        const text = initial.doc.toString();
        const from = text.indexOf('"😀"') + 1;
        const tx = initial.update({changes: {from, to: from + 2, insert: '舟'}});
        const after = projectInput(raw, tx);
        const folds = (state, source) => {
            const {byteAt} = projectedOffsets(source);
            return Array.from({length: state.doc.lines}, (_, index) => {
                const line = state.doc.line(index + 1);
                const range = foldable(state, line.from, line.to);
                return [byteAt(line.from), byteAt(line.to), range && [byteAt(range.from), byteAt(range.to)]];
            });
        };
        const {byteAt} = projectedOffsets(raw);
        console.log(JSON.stringify({mode, source: raw, after, edit: [byteAt(from), byteAt(from + 2), '舟'], beforeFolds: folds(initial, raw), afterFolds: folds(tx.state, after)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
