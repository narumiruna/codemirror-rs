// node html_programmable_scripts.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'html-programmable-scripts-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {html} = await load('@codemirror/lang-html');
    const js = await load('@codemirror/lang-javascript');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    Date.now = () => 1;
    const dialects = {js: js.javascriptLanguage, ts: js.typescriptLanguage, jsx: js.jsxLanguage, tsx: js.tsxLanguage};
    for (const [dialect, tag, before, body, after, token] of [
        ['js', 'script', '<script data-probe>', 'let mark = 2;\nconst result = calc(mark);', '</script>', ')'],
        ['ts', 'style', '<style data-probe>', 'type Box<T> = {x:T};\nlet mark = wrap<Box<T>>(x);', '</style>', ')'],
        ['jsx', 'attr', '<div onclick="', 'let mark = 1;\nlet v = <Box>{mark}</Box>;', '">content</div>', '}'],
        ['tsx', 'script', '<SCRIPT data-probe>', 'let mark = <T,>(x:T) => x;\nlet v = <Box>{mark(0)}</Box>;', '</script>', ')}</'],
        ['jsx', 'script', '<script data-probe=>', 'let mark =\n(<Tag>{value}</Tag>);', '</script bad>', ')'],
        ['js', 'STYLE', '<STYLE data-probe>', 'let mark = 1;\ncall(mark);', '</STYLE>', ')'],
    ]) {
        const lang = dialects[dialect];
        const base = html(tag === 'attr' ? {nestedAttributes: [{name: 'onclick', tagName: '', parser: lang.parser}]} : {
            nestedLanguages: [{tag, attrs: attrs => 'data-probe' in attrs, parser: lang.parser}],
        });
        for (const quoted of tag === 'STYLE' ? [false] : [false, true]) {
            const prefix = quoted ? '> ' : '';
            const doc = prefix + before + body.replaceAll('\n', '\n' + prefix) + after;
            const extensions = [quoted ? markdown({htmlTagLanguage: base, completeHTMLTags: false}) : base,
                js.javascriptLanguage.data.of({probe: true, autocomplete: js.localCompletionSource})];
            function snapshot(state) {
                const source = state.doc.toString(), tree = ensureSyntaxTree(state, source.length, 10000);
                let top = tree.resolveInner(source.indexOf('let') + 2, -1);
                while (!top.type.isTop) top = top.parent;
                assert.equal(top.name, 'Script', doc);
                let depth = 0;
                const nodes = [], packed = [];
                top.cursor().iterate(n => {
                    nodes.push([depth++, n.type.id, n.from, n.to]);
                    packed.push(n.tree ? '0' : '1');
                }, () => depth--);
                const sides = quoted ? [-1, 0, 1] : [-2, -1, 0, 1, 2, 4];
                const runs = [], rebased = [];
                for (let pos = 0; pos <= source.length; pos++) {
                    const value = sides.map(s => !state.languageDataAt('probe', pos, s)[0] ? '-' :
                        state.languageDataAt('commentTokens', pos, s)[0]?.block?.open === '{/*' ? 'X' : 'J').join('');
                    if (!runs.length || runs.at(-1)[1] !== value) runs.push([pos, value]);
                    if (dialect.endsWith('x')) {
                        const probe = pos - top.from;
                        const names = sides.map(side => (side < 1 ? top.from < probe : top.from <= probe) &&
                            (side > -1 ? probe < top.to : probe <= top.to) ? top.resolve(probe, side).name : '').join('|');
                        if (!rebased.length || rebased.at(-1)[1] !== names) rebased.push([pos, names]);
                    }
                }
                const probes = [source.indexOf('let ') + 6];
                const last = source.lastIndexOf('mark');
                if (last >= 0 && !probes.includes(last + 2)) probes.push(last + 2);
                if (quoted && source.includes('\n> ')) probes.push(source.indexOf('\n> ') + 2);
                const completion = probes.map(pos => {
                    tree.resolveInner(0, 1);
                    const active = state.languageDataAt('autocomplete', pos).includes(js.localCompletionSource);
                    const r = active && js.localCompletionSource(new CompletionContext(state, pos, true));
                    return [pos, active, r ? [r.from, r.options.map(o => [o.label, o.type])] : null];
                });
                return {nodes, packed: packed.join(''), runs, rebased, completion};
            }
            const initial = EditorState.create({doc, extensions});
            const at = doc.indexOf('mark'), closer = doc.lastIndexOf(token);
            assert(closer > at);
            const changes = [{from: at, to: at + 4, insert: 'renamed'}, {from: closer, to: closer + 1, insert: ''}];
            const original = snapshot(initial);
            const edit = initial.update({changes}), changed = snapshot(edit.state);
            const restored = snapshot(edit.state.update({changes: edit.changes.invert(initial.doc)}).state);
            assert.deepEqual(restored, original);
            console.log(JSON.stringify({dialect, tag, quoted, doc, changes, original, changed}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
