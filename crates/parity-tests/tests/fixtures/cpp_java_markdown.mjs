// node cpp_java_markdown.mjs <archive-root> > cpp_java_markdown.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'cpp-java-markdown-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {cppLanguage} = await load('@codemirror/lang-cpp');
    const {javaLanguage} = await load('@codemirror/lang-java');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const {styleTags, highlightTree, tags} = await load('@lezer/highlight');
    const {bracketMatching, bracketMatchingHandle, defineLanguageFacet, foldNodeProp, foldable, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const programData = defineLanguageFacet({probe: 'program'});
    const memberData = defineLanguageFacet({probe: 'members'});
    const data = languageDataProp.add(row => row.isTop ? (row.name === 'ClassContent' ? memberData : programData) : undefined);
    function fold(node, state) {
        assert.equal(state.sliceDoc(node.firstChild.from, node.firstChild.to), '{');
        return {from: node.firstChild.from, to: node.lastChild.from};
    }
    const closedBy = NodeProp.closedBy.add(row => row.name === '[' ? ['}'] : undefined);
    const handle = bracketMatchingHandle.add(row => row.name === '}' ? node => node.parent : undefined);
    const cpp = cppLanguage.configure({props: [data, styleTags({RawString: tags.atom}),
        foldNodeProp.add({CompoundStatement: fold}), closedBy, handle,
    ]});
    const java = javaLanguage.configure({top: 'ClassContent', props: [data, styleTags({StringLiteral: tags.atom}),
        foldNodeProp.add({Block: fold}), closedBy, handle,
    ]});
    const members = 'String label = "😀鳥";\r\nvoid ready() {\r\n  /*one\r\n    two*/\r\n  int[] a = {1};\r\n}\r\n';
    for (const [mode, source, language] of [
        ['cpp', '前\r\n\r\n> ```cpp-config\r\n> int f() {\r\n>   /* mark\r\n>      across */\r\n>   auto s = R"tag(😀舟)tag";\r\n>   int a[1] = {2};\r\n>   return a[0];\r\n> }\r\n> ```',
            markdown({codeLanguages: name => name === 'cpp-config' ? cpp : null})],
        ['java', '前\r\n\r\n```\r\n' + members + '```', markdown({defaultCodeLanguage: java})],
        ['java-direct', members, java],
    ]) {
        let hit = null;
        const bracket = bracketMatching({renderMatch(value) { hit = value; return []; }});
        const plugin = bracket.flat(Infinity).find(item => item instanceof ViewPlugin);
        const initial = EditorState.create({doc: source, extensions: [language, bracket]});
        const doc = initial.doc.toString();
        const from = doc.indexOf('😀');
        const edit = initial.update({changes: {from, to: from + 2, insert: '新'}});
        const after = projectInput(source, edit);
        const {byteAt} = projectedOffsets(source);
        const describe = (state, raw) => {
            const {byteAt} = projectedOffsets(raw);
            const codeAt = state.doc.toString().indexOf(mode === 'cpp' ? 'int f' : 'String label') + 1;
            let node = syntaxTree(state).resolveInner(codeAt, 1);
            while (node && !node.type.isTop) node = node.parent;
            const paint = [], folds = [], brackets = [];
            highlightTree(syntaxTree(state), {style: tagsHere => tagsHere.includes(tags.atom) ? 'atom' : ''},
                (from, to) => paint.push([byteAt(from), byteAt(to)]));
            {
                for (let i = 1; i <= state.doc.lines; i++) {
                    const line = state.doc.line(i);
                    const range = foldable(state, line.from, line.to);
                    folds.push([byteAt(line.from), byteAt(line.to), range ? [byteAt(range.from), byteAt(range.to)] : null]);
                }
                const cursor = r => r ? [byteAt(r.from), byteAt(r.to)] : null;
                const s = state.doc.toString();
                const bodyFrom = mode === 'cpp' ? s.indexOf('int f') : s.indexOf('String label');
                const bodyTo = mode === 'java-direct' ? s.length : s.lastIndexOf('```');
                for (let pos = bodyFrom; pos < bodyTo; pos++) {
                    if (s.charCodeAt(pos) >= 0xdc00 && s.charCodeAt(pos) <= 0xdfff) continue;
                    hit = null;
                    plugin.create({state: state.update({selection: {anchor: pos}}).state});
                    brackets.push([byteAt(pos), hit ? [cursor(hit.start), cursor(hit.end), hit.matched] : null]);
                }
            }
            return {probe: byteAt(codeAt), root: node?.name, data: state.languageDataAt('probe', codeAt), paint, folds, brackets};
        };
        console.log(JSON.stringify({mode, source, after, edit: [byteAt(from), byteAt(from + 2), '新'],
            before: describe(initial, source), next: describe(edit.state, after)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
