// node yaml_frontmatter_xml.mjs <archive-root> > yaml_frontmatter_xml.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(realpathSync(tmpdir()), 'codemirror-yaml-xml.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlLanguage, yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {xmlLanguage: xml} = await load('@codemirror/lang-xml');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {LanguageSupport, defineLanguageFacet, foldNodeProp, foldable, getIndentation, indentNodeProp, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const alt = defineLanguageFacet({probe: 'alternate'});
    const config = replaced => xml.configure({strict: true, props: [
        foldNodeProp.add({Element: node => ({from: node.firstChild.to - 1, to: node.lastChild.from + 1})}),
        indentNodeProp.add({Element: () => 27}),
        languageDataProp.add(type => replaced && type.isTop ? alt : undefined),
    ]});
    const yaml = replaced => yamlFrontmatter({content: new LanguageSupport(config(replaced), xml.data.of({probe: 'xml'}))});
    const slot = new Compartment();
    const source = '---\r\ntitle: [😀\r---\r\n<root id="😀">\r\n  <a>\r\n    content\r\n  </a>\r\n</root>';
    const start = EditorState.create({doc: source, extensions: [slot.of(yaml(false)), yamlLanguage.data.of({probe: 'yaml'})]});
    function capture(stage, state, raw) {
        const {byteAt} = projectedOffsets(raw);
        const range = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
        const doc = state.doc.toString();
        const tree = syntaxTree(state).topNode;
        const position = doc.indexOf('<root');
        const positions = [0, doc.indexOf('title'), position - 1, position, position + 1, doc.indexOf('content'), doc.length];
        const probes = positions.map(at => [byteAt(at), ...[-1, 1].map(side => [xml.isActiveAt(state, at, side), state.languageDataAt('probe', at, side)])]);
        const queries = [position, doc.indexOf('<a>'), doc.indexOf('content')].map(at => {
            const {from, to} = state.doc.lineAt(at);
            return [byteAt(at), getIndentation(state, at), byteAt(from), byteAt(to), range(foldable(state, from, to))];
        });
        console.log(JSON.stringify({stage, source: raw, body: range(tree.lastChild), regions: xml.findRegions(state).map(range), probes, queries}));
    }
    capture('initial', start, source);
    const shift = start.update({changes: {from: 4, insert: '新'}});
    const shifted = projectInput(source, shift);
    capture('shift', shift.state, shifted);
    const doc = shift.state.doc.toString();
    const from = doc.indexOf('"😀"');
    const changes = {from, to: from + '"😀"'.length};
    assert.throws(() => shift.state.update({changes}).state, error => {
        const match = /^No parse at (\d+)$/.exec(error.message);
        assert(match, error.message);
        const attempted = shifted.replace('"😀"', '');
        console.log(JSON.stringify({stage: 'reject', attempted, at: projectedOffsets(attempted).byteAt(Number(match[1]))}));
        return true;
    });
    capture('replace', shift.state.update({effects: slot.reconfigure(yaml(true))}).state, shifted);
    capture('retained', start, source);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
