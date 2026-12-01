// node xml_markdown_mount.mjs <archive-root> > xml_markdown_mount.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-xml-markdown.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {xmlLanguage: stock} = await load('@codemirror/lang-xml');
    const {bracketMatching, bracketMatchingHandle, foldNodeProp, foldable, getIndentation, indentNodeProp} = await load('@codemirror/language');
    const {ViewPlugin} = await load('@codemirror/view');
    const source = '😀 Markdown\r\n\r\n```mx options\r\n<root id="😀">\r\n  data 一号\r\n</root>\r\n```\r\n\r\n> ```other\r\n> <item>\r\n>   data 二号\r\n> </item>\r\n> ```';
    let result;
    const matching = bracketMatching({renderMatch(hit) { result = hit; return []; }});
    const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
    assert(plugin);
    const configured = stock.configure({props: [
        foldNodeProp.add({Element: node => ({from: node.firstChild.to - 1, to: node.lastChild.from + 1})}),
        indentNodeProp.add({Element: () => 19}),
        bracketMatchingHandle.add({OpenTag: node => node.firstChild}),
    ]}, 'xml-mounted');
    const markdownExtension = markdown({codeLanguages(label) {
        assert.notEqual(label, 'mx options');
        return label === 'mx' ? configured : null;
    }, defaultCodeLanguage: configured});
    const start = EditorState.create({doc: source, extensions: [markdownExtension, matching, stock.data.of({probe: 'xml'})]});
    const from = start.doc.toString().indexOf('😀', 2);
    const edit = start.update({changes: {from, to: from + 2, insert: '鳥'}});
    for (const [stage, raw, state] of [['before', source, start], ['after', projectInput(source, edit), edit.state]]) {
        const {byteAt} = projectedOffsets(raw);
        const doc = state.doc.toString();
        const range = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
        const regions = stock.findRegions(state).map(range);
        const queries = [];
        for (const [name, content] of [['root', 'data 一号'], ['item', 'data 二号']]) {
            const pos = doc.indexOf(`<${name}`);
            const caret = state.doc.lineAt(pos);
            const indent = doc.indexOf(content);
            const fold = foldable(state, caret.from, caret.to);
            result = null;
            plugin.create({state: state.update({selection: {anchor: pos}}).state});
            queries.push({at: byteAt(pos), line: [byteAt(caret.from), byteAt(caret.to)], indent: byteAt(indent),
                indentColumn: getIndentation(state, indent), data: state.languageDataAt('probe', pos, 1),
                active: stock.isActiveAt(state, pos, 1), fold: range(fold),
                bracket: result && [range(result.start), range(result.end), result.matched]});
        }
        console.log(JSON.stringify({stage, source: raw, regions, queries}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
