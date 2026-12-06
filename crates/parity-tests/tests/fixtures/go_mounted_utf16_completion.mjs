// node go_mounted_utf16_completion.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'go-mounted-completion-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const pinnedGo = await load('@codemirror/lang-go');
    const inventory = JSON.parse(readFileSync(new URL('../../../../docs/codemirror-upstream-exports.json', import.meta.url)));
    const [{exports}] = inventory.packages.find(({name}) => name === '@codemirror/lang-go').modules;
    assert.deepEqual(Object.keys(pinnedGo).sort(), [...exports].sort());
    const {go, goLanguage, localCompletionSource, snippets} = pinnedGo;
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');

    const full = go();
    const configured = goLanguage.configure({strict: true}, 'strict Go');
    const long = 'q'.repeat(260);
    const body = ['package p', 'import alias "fmt"', 'var é𐐀global = 0',
        'func f(param int) {', '  var same = 0', '  if condition {', '    var same = 1',
        '    _ = é𐐀prefix', '    _ = "es\\u1234"', '    /*\ud800*/ _ = obj.field', '  }',
        `  _ = é${long}`, '  _ = query', '  var later = 3', '}', 'func next() {}'];
    const quoted = ['Intro 🦀\ud800', '', '> ```go', ...body.map(line => `> ${line}`), '> ```', ''];
    const frontmatter = ['---', 'title: 🦀\udc00', '---', ...body];
    const md = markdown({codeLanguages: info => info === 'go' ? configured : null}).language;
    const fm = yamlFrontmatter({content: configured}).language;
    const probes = [['package p', 0], ['package p', 7], ['alias', 3], ['param', 3],
        ['é𐐀prefix', 2], ['é𐐀prefix', 7], ['\\u1234', 4], ['obj.field', 4], ['obj.field', 8],
        [long, long.length], ['query', 3], ['next()', 0]];
    const units = text => text.split('').map(ch => ch.charCodeAt(0));
    const option = ({label, type}) => [units(label), type];
    const result = (fn, state, at, explicit) => {
        const hit = fn(new CompletionContext(state, at, explicit));
        if (!hit) return null;
        const fixed = fn !== localCompletionSource;
        if (fixed) assert.deepEqual(hit.options.slice(0, snippets.length), snippets);
        return [hit.from, fixed ? null : hit.options.map(option)];
    };
    function capture(state, positions) {
        const view = {state, dispatch(tr) { this.state = tr.state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        state = view.state;
        const queries = positions.map(at => {
            const sources = state.languageDataAt('autocomplete', at, -1);
            if (sources.length) {
                assert.equal(sources.length, 2);
                assert.equal(sources[1], localCompletionSource);
            }
            return {at, installed: [false, true].map(explicit => sources.map(fn => result(fn, state, at, explicit))),
                local: [false, true].map(explicit => result(localCompletionSource, state, at, explicit))};
        });
        return {state, queries};
    }
    for (const [name, lines, extensions, queries, oldName, insert] of [
        ['bare Go', body, [configured], probes, 'é𐐀global', '𐐁renamed'],
        ['quoted Go without support', quoted, [md], [...probes, ['Intro', 3], ['> package', 1]], 'é𐐀global', '𐐁renamed'],
        ['quoted Go with support', quoted, [md, full.support], [...probes, ['Intro', 3], ['> package', 1], ['>   }', 1]],
            'é𐐀global', '𐐁renamed'],
        ['Go front matter body', frontmatter, [fm, full.support], [...probes, ['title', 3]], 'é𐐀global', '𐐁renamed'],
        ['standalone source in JSON', ['[123, "😀", true]'], [jsonLanguage, full.support],
            [['123', 2], ['😀', 1], ['true', 2]], '123', '54321'],
    ]) {
        const doc = Text.of(lines);
        const pos = (needle, offset) => {
            const index = doc.toString().indexOf(needle);
            assert(index >= 0, needle);
            return index + offset;
        };
        const positions = queries.map(([needle, offset]) => pos(needle, offset));
        positions.push(doc.length);
        const config = [...extensions, EditorState.lineSeparator.of('::')];
        const before = capture(EditorState.create({doc, extensions: config}), positions);
        const from = pos(oldName, 0), to = from + oldName.length;
        const tr = before.state.update({changes: {from, to, insert}});
        const after = capture(tr.state, positions.map(at => tr.changes.mapPos(at)));
        const retained = capture(before.state, positions);
        assert.deepEqual(retained.queries, before.queries);
        console.log(JSON.stringify({name, lines: lines.map(units), queries: before.queries,
            edit: [from, to, units(insert)], after: after.queries}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
