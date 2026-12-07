// node crates/languages/tests/fixtures/yaml_ranged_frontmatter.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-ranged-mounts-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {css, cssCompletionSource} = await load('@codemirror/lang-css');
    const {IterMode, NodeProp, Parser} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {LanguageSupport, ensureSyntaxTree, getIndentation} = await load('@codemirror/language');
    const cssSupport = css();
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const calls = [];
    class Body extends Parser {
        createParse(input, fragments, ranges) {
            const source = input.read(0, input.length);
            calls.push([units(source), ranges.map(r => [r.from, r.to])]);
            const language = source.includes('css') ? cssSupport.language : jsonLanguage;
            return language.parser.startParse(input, fragments, ranges);
        }
    }
    const language = {parser: new Body()};
    const make = withSupport => yamlFrontmatter({content: withSupport ? new LanguageSupport(language, cssSupport.support) : language});
    const parser = make(false).language.parser;
    function rows(tree) {
        const result = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(n) { result.push([depth++, n.name, n.from, n.to]); }, leave() { depth--; }});
        return result;
    }
    // Odd-numbered pieces are selected. Even-numbered pieces are input gaps.
    for (const pieces of [
        ['css!', '---\ntitle: [[[,}\n---\na { ---x: 😀 }', '?'],
        ['css!', '--', '<cut>', '-\nkey: [a', 'XX', ', b]\n---\na { --x: 0;', 'YY', ' color: red }', '!'],
        ['json;', '---\nname: "\ud800"\n--', 'gap', '-\n{"key": [', 'A', '1,2', 'B', ']}', '?'],
        ['css;', '---\nbody: unterminated\n'],
        ['css;', '---\n---\n'],
        ['css;un', '', 'used'],
        ['none'],
        ['xxx ', '[0', 'gap', ',1]', ' ignored'],
    ]) {
        const source = pieces.join(''), ranges = [];
        let pos = 0;
        for (const [i, piece] of pieces.entries()) {
            if (i % 2) ranges.push([pos, pos + piece.length]);
            pos += piece.length;
        }
        calls.length = 0;
        const tree = parser.parse(source, [], ranges.map(([from,to]) => ({from,to})));
        const mounts = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(n) {
            const m = n.tree?.prop(NodeProp.mounted);
            if (m) { assert.equal(m.overlay, null); mounts.push([n.name,n.from,n.to,rows(m.tree)]); }
        }});
        const strictBody = yamlFrontmatter({content: jsonLanguage.configure({strict: true})});
        let strictError = null;
        try { strictBody.language.parser.parse(source, [], ranges.map(([from,to]) => ({from,to}))); }
        catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            assert(error instanceof SyntaxError && match);
            strictError = Number(match[1]);
        }
        console.log(JSON.stringify({units: units(source), ranges, outer: rows(tree), mounts, calls, strictError}));
    }
    const source = '---\ntype: css\n---\na { --tone: red; color: var(--tone) }';
    for (const support of [false,true]) {
        let state = EditorState.create({doc: source, extensions: make(support)});
        const steps = [];
        function snapshot() {
            const tree = ensureSyntaxTree(state, state.doc.length, 10000);
            const text = state.doc.toString(), at = text.lastIndexOf('--tone') + 4;
            const positions = [text.indexOf('type'),text.indexOf('a {'),at];
            const completion = positions.map(p => state.languageDataAt('autocomplete',p).map(cb => {
                assert.equal(cb, cssCompletionSource);
                const r = cb(new CompletionContext(state,p,true));
                return r && [r.from,r.options.map(o => o.label)];
            }));
            const body = tree.topNode.lastChild;
            return {body: body.name, completion, positions, indent: positions.map(p => getIndentation(state,p))};
        }
        steps.push(snapshot());
        for (const [needle, insert] of [['css','json'], ['json','css'], ['--tone:','--shade:']]) {
            const from = state.doc.toString().indexOf(needle);
            state = state.update({changes: {from,to:from+needle.length,insert}}).state;
            steps.push(snapshot());
        }
        console.log(JSON.stringify({source, support, steps}));
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
