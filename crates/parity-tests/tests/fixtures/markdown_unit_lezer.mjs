// TMPDIR=<scratch> node markdown_unit_lezer.mjs <offline-archive-root> > markdown_unit_lezer.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-lezer-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, ensureSyntaxTree, languageDataProp, syntaxTree} = await load('@codemirror/language');
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {lezerLanguage} = await load('@codemirror/lang-lezer');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const bounds = ({from, to}) => [from, to];
    const marker = new NodeProp();
    const facet = defineLanguageFacet({probe: 'named'});
    const named = lezerLanguage.configure({props: [marker.add({Grammar: 'named'}),
        languageDataProp.add({Grammar: facet}), styleTags({'RuleDeclaration/RuleName': tags.labelName})]});
    const fallback = lezerLanguage.configure({props: [marker.add({Grammar: 'fallback'})]});
    const strict = named.configure({strict: true});
    const data = lezerLanguage.data.of({probe: 'fallback'});
    const options = {codeLanguages: word => word === 'lezer' || word === '\ud800' ? named : null,
        defaultCodeLanguage: fallback};
    const tagNames = new Map(Object.entries(tags).filter(([, tag]) => typeof tag === 'object')
        .flatMap(([name, tag]) => [[tag, name], [tags.definition(tag), `${name}.definition`]]));
    const editor = (doc, extension) => EditorState.create({doc, extensions: [extension, data]});
    function complete(state) {
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree?.length, state.doc.length);
        if (tree !== syntaxTree(state)) state = state.update({}).state;
        assert.equal(tree, syntaxTree(state));
        return state;
    }

    function capture(state) {
        const lines = Array.from({length: state.doc.lines}, (_, i) => units(state.doc.line(i + 1).text));
        const tree = syntaxTree(state);
        const overlays = [], highlights = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            assert.deepEqual(ranges, node.node.getChildren('CodeText').map(bounds));
            const origin = ranges[0][0], nodes = [];
            let depth = 0;
            mount.tree.iterate({
                enter({type, from, to}) { nodes.push([depth++, type.id, type.name, origin + from, origin + to]); },
                leave() { depth--; },
            });
            overlays.push({kind: node.name, host: bounds(node), ranges, nodes, marker: mount.tree.type.prop(marker)});
        }});
        highlightTree(tree, {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) highlights.at(-1)[1] = to;
            else highlights.push([from, to, style]);
        });
        const regions = lezerLanguage.findRegions(state).map(bounds);
        const active = Array.from({length: state.doc.length + 1}, (_, at) => [-1, 1].map(side => {
            const metadata = state.languageDataAt('probe', at, side);
            const comment = state.languageDataAt('commentTokens', at, side)[0]?.line;
            assert.equal(lezerLanguage.isActiveAt(state, at, side), metadata[0] === 'fallback');
            assert(metadata.length <= 1);
            return ({named: 'N', fallback: 'F'})[metadata[0]] ?? (comment === '//' ? 'L' : '-');
        }).join('')).join('');
        return {lines, overlays, highlights, regions, active};
    }

    const doc = Text.of([
        '# 😀', '', '> ```lezer\uFEFFopts', '> @top Main { /* 😀 \r\ncontinued', '> tail */ @digit+ }', '> ```', '',
        '- ```\ud800 extra', '  // pair 😀\r still comment', '  @top Item { "😀" }', '  ```', '',
        '```LEZER', '@top Alt { "x" }', '```', '', '```', '@top Plain { @asciiLetter }', '```', '',
        '    @top Indented {', '      "hi"', '    }', '', '```lezer', '```', '',
        '> ```lezer', '> @top Multi { /* before\r💡', '> still\r\ncomment */ "a\\\ud800b"',
        '> | @digit+ } // CR\redge', '> ```',
    ]);
    const calls = [];
    const mixedExtension = markdown({...options, codeLanguages(word) {
        calls.push(units(word));
        return options.codeLanguages(word);
    }});
    emit({name: 'bare', ...capture(complete(editor(doc, commonmarkLanguage)))});
    emit({name: 'configured', ...capture(complete(editor(doc, mixedExtension))), calls});

    const strictDoc = Text.of([
        '> ```lezer', '> @top Main {', '> @digit }', '> ```', '', '- ```other', '  @top Kept { "😀" }', '  ```',
    ]);
    const strictExtension = markdown({codeLanguages: word => word === 'lezer' ? strict : null,
        defaultCodeLanguage: fallback});
    let state = complete(editor(strictDoc, strictExtension));
    emit({name: 'strict initial', ...capture(state)});
    const prefix = '# Shift 😀\n\n';
    state = complete(state.update({changes: {from: 0, insert: prefix}}).state);
    emit({name: 'strict shift', edit: [0, 0, units(prefix)], ...capture(state)});
    const at = state.doc.toString().indexOf('@digit');
    const broken = state.doc.replace(at, at, Text.of(['\ud800 ']));
    assert.throws(() => strictExtension.language.parser.parse(broken.toString()), {
        name: 'SyntaxError', message: `No parse at ${at}`,
    });
    assert.throws(() => state.update({changes:{from:at,insert:'\ud800 '}}).state,
        {name:'SyntaxError',message:`No parse at ${at}`});
    emit({name: 'strict rejection', edit: [at, at, units('\ud800 ')], error:at});
    emit({name: 'permissive recovery', ...capture(complete(editor(broken, markdown(options))))});
    state = complete(state.update({changes:{from:at,to:at+6,insert:'@asciiLetter'}}).state);
    emit({name: 'strict valid edit', edit: [at, at + 6, units('@asciiLetter')], ...capture(state)});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
