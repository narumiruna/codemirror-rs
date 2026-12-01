// node yaml_frontmatter_lr_bodies.mjs <archive-root> > yaml_frontmatter_lr_bodies.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-lr-bodies-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {cppLanguage: cpp} = await load('@codemirror/lang-cpp');
    const {goLanguage: go} = await load('@codemirror/lang-go');
    const {javaLanguage: java} = await load('@codemirror/lang-java');
    const {rustLanguage: rust} = await load('@codemirror/lang-rust');
    const {Compartment, EditorState} = await load('@codemirror/state');
    const {LanguageSupport, bracketMatching, defineLanguageFacet, foldNodeProp, foldable,
        getIndentation, indentNodeProp, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {ViewPlugin} = await load('@codemirror/view');
    const alt = defineLanguageFacet({probe: 'alternate'});
    const names = ['yaml', 'cpp', 'go', 'java', 'rust'];
    console.log(JSON.stringify({packages: names.map(key => {
        const {name, version, integrity, commit} = pins.get(`@codemirror/lang-${key}`);
        return {name, version, integrity, commit};
    })}));
    for (const [language, base, mode, block, body] of [
        ['cpp', cpp, null, 'CompoundStatement', 'int f() {\r\n  /* 😀 */\r  return 1;\r\n}'],
        ['go', go, null, 'Block', 'package p\r\nfunc f() {\r\n  /* 😀 */\r  return\r\n}'],
        ['java', java, 'ClassContent', 'Block', 'void f() {\r\n  /* 😀 */\r  return;\r\n}'],
        ['rust', rust, null, 'Block', 'fn f() {\r\n  /* 😀 */\r  return;\r\n}'],
    ]) {
        const config = replaced => base.configure({strict: true, ...(mode ? {top: mode} : {}), props: [
            indentNodeProp.add({[block]: cx => {
                assert.equal(cx.state.sliceDoc(cx.node.from, cx.node.from + 1), '{');
                return cx.baseIndent + 7;
            }}),
            foldNodeProp.add({[block]: (node, state) => {
                assert.equal(state.sliceDoc(node.from, node.from + 1), '{');
                return {from: node.from, to: node.to};
            }}),
            NodeProp.closedBy.add({'{': [']']}),
            languageDataProp.add(node => replaced && node.isTop ? alt : undefined),
        ]});
        const extension = replaced => yamlFrontmatter({content: new LanguageSupport(config(replaced), base.data.of({probe: language}))});
        let bracket;
        const matcher = bracketMatching({renderMatch(value) { bracket = value; return []; }});
        const plugin = matcher.flat(Infinity).find(item => item instanceof ViewPlugin);
        const slot = new Compartment();
        const source = '---\r\nname: 舟😀\r---\r\n' + body;
        const initial = EditorState.create({doc: source, extensions: [slot.of(extension(false)), yamlLanguage.data.of({probe: 'yaml'}), matcher]});
        function inspect(label, state, raw) {
            const s = state.doc.toString(), {byteAt} = projectedOffsets(raw);
            const span = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
            const tree = syntaxTree(state), outerBody = tree.topNode.lastChild;
            let bodyTree;
            tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
                if (node.name === 'Body') bodyTree = node.tree?.prop(NodeProp.mounted)?.tree;
            }});
            assert.ok(bodyTree);
            const open = s.indexOf('{'), close = s.lastIndexOf('}');
            const probes = [s.indexOf('name'), outerBody.from, outerBody.from + 1, open, close, s.length];
            const data = probes.map(at => [byteAt(at), ...[-1, 1].map(side => [base.isActiveAt(state, at, side), state.languageDataAt('probe', at, side)])]);
            const line = state.doc.lineAt(open);
            const indent = state.doc.lineAt(s.indexOf('return')).from;
            const brackets = [open, open + 1, close + 1].map(at => {
                bracket = null;
                plugin.create({state: state.update({selection: {anchor: at}}).state});
                return [byteAt(at), bracket ? [span(bracket.start), span(bracket.end), bracket.matched] : null];
            });
            return {label, raw, body: span(outerBody), root: bodyTree?.type.name,
                regions: base.findRegions(state).map(span), data, brackets,
                indent: [byteAt(indent), getIndentation(state, indent)],
                fold: [byteAt(line.from), byteAt(line.to), span(foldable(state, line.from, line.to))]};
        }
        const shifted = initial.update({changes: {from: 4, insert: '新'}});
        const raw = projectInput(source, shifted);
        const at = shifted.state.doc.toString().indexOf('return');
        const {byteAt} = projectedOffsets(raw);
        const edit = shifted.state.update({changes: {from: at, insert: '/*舟*/ '}});
        const edited = projectInput(raw, edit);
        const replaced = edit.state.update({effects: slot.reconfigure(extension(true))}).state;
        const badAt = edit.state.doc.toString().lastIndexOf('}');
        assert.throws(() => edit.state.update({changes: {from: badAt, to: badAt + 1}}).state, /No parse at/);
        const stages = [inspect('initial', initial, source), inspect('shift', shifted.state, raw),
            inspect('edit', edit.state, edited), inspect('replace', replaced, edited), inspect('retained', initial, source)];
        console.log(JSON.stringify({language, source, stages, edits: [[5, 5, '新'], [byteAt(at), byteAt(at), '/*舟*/ ']], reject: projectedOffsets(edited).byteAt(badAt)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
