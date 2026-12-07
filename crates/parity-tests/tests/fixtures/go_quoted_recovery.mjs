// node go_quoted_recovery.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'go-quoted-recovery-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {go, goLanguage, localCompletionSource} = await load('@codemirror/lang-go');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {forceParsing, getIndentation, foldable, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const doc = ['outer 🦀', '', '> ```go', '> package p', '> func f(param int) {', '>   var local = 1',
        '>   _ = helper(x.,', '>     local)', '>   _ = "["', '> }', '> ```', '', 'outside'].join('\n');
    const md = markdown({codeLanguages: () => goLanguage}).language;
    const span = r => r ? [r.from, r.to] : null;

    function capture(s) {
        const view = {state: s, dispatch(tr) { this.state = tr.state; }};
        assert(forceParsing(view, s.doc.length, 5000));
        const state = view.state, source = state.doc.toString();
        const folds = Array.from({length: state.doc.lines}, (_, i) => {
            const line = state.doc.line(i + 1);
            return span(foldable(state, line.from, line.to));
        });
        const columns = Array.from({length: state.doc.length + 1}, (_, i) => getIndentation(state, i));
        const brackets = [];
        for (let i = 0; i < source.length; i++) {
            if (!'()[]{}'.includes(source[i])) continue;
            for (const direction of [-1, 1]) {
                const at = i + (direction < 0 ? 1 : 0), hit = matchBrackets(state, at, direction);
                brackets.push([at, direction, hit ? [span(hit.start), span(hit.end), hit.matched] : null]);
            }
        }
        const probes = [['outer', 4], ['x.', 2], ['    local', 7], ['"[', 2], ['> }', 1], ['outside', 4]];
        const completions = probes.map(([needle, offset]) => {
            const at = source.indexOf(needle) + offset;
            const installed = state.languageDataAt('autocomplete', at, -1).includes(localCompletionSource);
            const local = installed ? localCompletionSource(new CompletionContext(state, at, true)) : null;
            return [at, installed, local ? [local.from, local.options.map(o => o.label)] : null];
        });
        let root = syntaxTree(state).resolveInner(source.indexOf('helper') + 2, -1);
        while (root.name !== 'SourceFile') root = root.parent;
        const rows = [];
        root.cursor().iterate(n => { rows.push([n.type.id, n.from, n.to]); });
        return {folds, columns, brackets, completions, rows, regions: goLanguage.findRegions(state).map(span)};
    }

    const state = EditorState.create({doc, extensions: [md, go().support]});
    const at = doc.indexOf('x.') + 2;
    const before = capture(state), after = capture(state.update({changes: {from: at, insert: 'field'}}).state);
    assert(before.rows.some(r => r[0] === 0));
    assert(!after.rows.some(r => r[0] === 0));
    console.log(JSON.stringify({doc, at, before, after}));
} finally {
    rmSync(dir, {recursive: true, force: true});
}
