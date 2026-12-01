// node xml_configured_services.mjs <archive-root> > xml_configured_services.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-xml-services.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {EditorState} = await load('@codemirror/state');
    const {NodeProp} = await load('@lezer/common');
    const {bracketMatching, bracketMatchingHandle, foldable, foldNodeProp, getIndentation, indentNodeProp} = await load('@codemirror/language');
    const {ViewPlugin} = await load('@codemirror/view');
    const cases = [
        ['stock', []],
        ['custom', [
            foldNodeProp.add({Element: node => ({from: node.firstChild.to - 1, to: node.lastChild.from + 1})}),
            indentNodeProp.add({Element: cx => cx.baseIndent + 7, OpenTag: cx => cx.continue() + 1}),
            bracketMatchingHandle.add({OpenTag: node => node.firstChild, CloseTag: node => node.lastChild}),
        ]],
        ['remove', [
            foldNodeProp.add(type => type.name === 'Element' ? null : undefined),
            indentNodeProp.add({Element: () => null}),
            bracketMatchingHandle.add({OpenTag: () => null}),
            NodeProp.openedBy.add({CloseTag: ['SelfClosingTag']}),
        ]],
    ];
    const before = '  <r a="😀">\r\n    <inner b="אב">\r\n      data\r\n    </inner>\r\n  </r>';
    for (const [mode, props] of cases) {
        const language = props.length ? xmlLanguage.configure({props}) : xmlLanguage;
        let hit;
        const matching = bracketMatching({renderMatch(value) { hit = value; return []; }});
        const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
        assert(plugin);
        const initial = EditorState.create({doc: before, extensions: [language, matching]});
        const from = initial.doc.toString().indexOf('😀');
        const edit = initial.update({changes: {from, to: from + 2, insert: '名'}});
        for (const [stage, source, base] of [['before', before, initial], ['after', projectInput(before, edit), edit.state]]) {
            const {units, byteAt} = projectedOffsets(source);
            const range = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
            const queries = [], hits = [];
            for (let n = 1; n <= base.doc.lines; n++) {
                const {from, to} = base.doc.line(n);
                queries.push([byteAt(from), byteAt(to), getIndentation(base, from), range(foldable(base, from, to))]);
            }
            const attr = base.doc.toString().indexOf('a=');
            queries.push([byteAt(attr), byteAt(attr), getIndentation(base, attr), null]);
            let pos = 0;
            for (const part of ['', ...source.match(/\r\n|[^]/gu)]) {
                pos += part === '\r\n' ? 1 : part.length;
                hit = null;
                plugin.create({state: base.update({selection: {anchor: pos}}).state});
                if (hit) hits.push([byteAt(pos), range(hit.start), range(hit.end), hit.matched]);
            }
            assert.equal(pos, units);
            console.log(JSON.stringify({mode, stage, source, queries, hits}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
