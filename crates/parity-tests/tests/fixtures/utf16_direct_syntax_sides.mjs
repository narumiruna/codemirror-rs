// node crates/parity-tests/tests/fixtures/utf16_direct_syntax_sides.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'direct-syntax-sides-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {defineLanguageFacet, sublanguageProp} = await load('@codemirror/language');
    const {javascript} = await load('@codemirror/lang-javascript');
    const {wastLanguage} = await load('@codemirror/lang-wast');
    const units = str => str.split('').map(unit => unit.charCodeAt(0));
    const selectors = [-3, -2, -1.5, -1, -0.5, -0, 0, 0.5, 1, 1.5, 2, 3, 4, NaN, -Infinity, Infinity];
    const wast = {language: wastLanguage, support: []};
    const jsx = javascript({jsx: true});
    const tsx = javascript({jsx: true, typescript: true});
    const tail = 'const n = 4; const m = 7;';
    // Require packed lookup for the designated cases. Compare any available
    // native layout against the actual configured parser, including recovery.
    for (const [mode, {language, support}, strict, lines, cold] of [
        ['wast', wast, true, [';; lead', '', '(module  (data "😀") (func))', ';; end']],
        ['wast', wast, true, ['  (module (func) (func))']],
        ['wast', wast, true, [' (module (data "' + 'x'.repeat(1025) + '😀"))']],
        ['wast', wast, false, [' (module (func ?ignored)', ' ;; end']],
        ['jsx', jsx, true, ['  <Panel attr="😀" />;', 'const n = <p>{4}</p>;']],
        ['tsx', tsx, true, ['const node: T = <Panel attr="😀" />;', '  const n = 1;']],
        ['jsx', jsx, false, ['const el = <Panel label="😀" data={1}>text</Panel>;', tail], true],
        ['tsx', tsx, false, ['const el: T = <Panel label="😀" data={1}>text</Panel>;', tail], true],
        ['tsx', tsx, false, ['const f = foo < bar > baz; const el = <Panel />;'], true],
        ['jsx', jsx, false, ['const n = (;', '  <Panel label="😀" />;'], false],
        ['js', javascript(), false, ['const el = "😀";', tail], false],
    ]) {
        // The recovered WAST fixture does not match the pin's buffer layout.
        const sides = mode === 'wast' && !strict ? selectors.filter(side => side !== -2) : selectors;
        let observed;
        const custom = defineLanguageFacet({probe: 'sub'});
        const withRule = mode === 'wast' ? language.configure({strict, props: [sublanguageProp.add({
            Module: [{type: 'extend', facet: custom, test: node => {
                observed = [node.name, node.from, node.to];
                return true;
            }}],
        })]}) : language.configure({strict});
        const state = EditorState.create({doc: Text.of(lines), extensions: [withRule, support]});
        const samples = [];
        for (let at = 0; at <= state.doc.length + 1; at++) {
            const results = sides.map(side => {
                observed = null;
                if (mode === 'wast') {
                    assert.deepEqual(state.languageDataAt('probe', at, side), ['sub']);
                    assert(observed);
                    return observed;
                }
                return state.languageDataAt('commentTokens', at, side).map(({block}) => block.open === '{/*' ? 'X' : 'J').join('');
            });
            // Pinned data changes only when the resolved node or its language changes.
            if (JSON.stringify(results) !== JSON.stringify(samples.at(-1)?.[1])) samples.push([at, results]);
        }
        const tree = cold == null ? null : withRule.parser.parse(state.doc.toString());
        const names = tree ? Array.from({length: state.doc.length + 2}, (_, pos) =>
            [-1, 0, 1].map(side => tree.resolve(pos, side).name)) : undefined;
        console.log(JSON.stringify({mode, strict, names, lines: lines.map(units), sides: sides.map(value => Object.is(value, -0) ? '-0' : String(value)), samples, cold}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
