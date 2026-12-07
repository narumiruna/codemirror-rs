// node go_picker_identity.mjs <offline archive root> > go_picker_identity.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'go-picker-'));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const pkg = await load('@codemirror/lang-go');
    assert.equal(pins.get('@codemirror/lang-go').version, '6.0.1');
    assert.equal(pins.get('@lezer/common').version, '1.5.7');
    assert.deepEqual(Object.keys(pkg).sort(), ['go', 'goLanguage', 'localCompletionSource', 'snippets']);
    const {go, goLanguage, localCompletionSource, snippets} = pkg;
    const {EditorState} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {ensureSyntaxTree, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    Date.now = () => 0;
    const a = go(), b = go();
    assert.equal(a.language, goLanguage);
    assert.equal(b.language, goLanguage);
    const base = EditorState.create({doc: '', extensions: a});
    const fixed = base.languageDataAt('autocomplete', 0)[0];
    const other = EditorState.create({extensions: b}).languageDataAt('autocomplete', 0)[0];
    const c = new CompletionContext(base, 0, true);
    const x = fixed(c).options, y = other(c).options;
    assert.notEqual(fixed, other);
    assert.equal(x, fixed(c).options);
    assert.notEqual(x, y);
    x.forEach((o, i) => { assert.equal(o, y[i]); if (i < snippets.length) assert.equal(o, snippets[i]); });

    const body = 'package p\nvar global = 1\nfunc f(arg int) {\n var dup = 1\n if arg > 0 {\n  var dup = 2\n  use(inner)\n }\n use(outer)\n}\nfunc g(arg int) {\n var dup = 3\n use(other)\n}\n';
    const inside = ['inner)', 'outer)', 'other)'];
    const q = s => s.split('\n').map(l => '> ' + l).join('\n');
    const padded = body.replace('use(inner)', '// PAD\n  use(inner)').replace('use(other)', '// PAD\n use(other)');
    const strict = goLanguage.configure({strict: true});
    for (const [mode, template, repeated, count, extension, probes, replace, insert] of [
        ['packed', body, '', 0, goLanguage, inside, 'global', 'global'],
        ['shifted', padded, 'x', 2700, goLanguage, inside, 'global', 'firstLong'],
        ['shifted packed rows', 'package p\nPADfunc probe(arg int) { var dup = 1; use(unique) }\nPAD', 'var pad = 0\n', 280, goLanguage, ['unique'], 'package p', 'package larger'],
        ['repeat', 'package p\nPADvar tail = 1\n', 'var dup = 1\n', 5000, goLanguage, ['package'], 'package p', 'package shifted'],
        ['markdown', 'word\n\n> ```go\n' + q(padded) + '\n> ```\n', 'x', 2700,
            markdown({codeLanguages: () => strict}).language, ['word', '> ```go', ...inside, '>  if'], 'global', 'firstLong'],
        ['yaml', '---\nkey: one\n---\n' + padded, 'x', 2700, yamlFrontmatter({content: goLanguage}).language,
            ['key', ...inside], 'one', 'longer'],
        ['foreign', '[1234,"string",true]', '', 0, jsonLanguage, ['1234', 'string', 'true'], '1234', '12345'],
        ['prefix', 'package p\nvar first = 1\nPADvar tail = 2\nuse\n', '// pad\n', 1000, a.language,
            ['package', 'tail =', 'use'], '', ''],
    ]) {
        const source = template.replaceAll('PAD', repeated.repeat(count));
        const make = doc => EditorState.create({doc, extensions: [extension, a.support]});
        const finish = state => {
            const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, state.doc.length, 5000));
            return view.state;
        };
        // Intern by JS object, never by label. Compress consecutive IDs only
        // when both label and type are identical (the long repeat case).
        let serial = 0;
        const ids = new WeakMap();
        const capture = state => probes.map(needle => {
            const at = state.doc.toString().indexOf(needle) + 1;
            assert(at > 0);
            const ctx = new CompletionContext(state, at, true);
            const local = localCompletionSource(ctx), fixedHit = fixed(ctx);
            let runs = null;
            if (local) {
                assert.notEqual(local.options, localCompletionSource(ctx).options);
                runs = [];
                for (const o of local.options) {
                    if (!ids.has(o)) ids.set(o, ++serial);
                    const id = ids.get(o), last = runs.at(-1);
                    if (last && last[0] + last[1] === id && last[2] === o.label && last[3] === o.type) last[1]++;
                    else runs.push([id, 1, o.label, o.type]);
                }
            }
            return [at, fixedHit?.from ?? null, local?.from ?? null, runs];
        });
        let state = make(source);
        const steps = [];
        if (mode !== 'prefix') state = finish(state);
        const original = state;
        const before = capture(state);
        assert.deepEqual(capture(state), before);
        steps.push(before);
        let change = null;
        if (mode === 'prefix') {
            const published = syntaxTree(state);
            assert(published.length < state.doc.toString().indexOf('tail'));
            assert(ensureSyntaxTree(state, state.doc.length, 5000));
            assert.equal(syntaxTree(state), published);
            assert.deepEqual(capture(state), before);
            steps.push(capture(finish(state)));
        } else {
            const from = source.indexOf(replace);
            change = [from, from + replace.length, insert];
            steps.push(capture(state.update({}).state));
            state = finish(state.update({changes: {from, to: change[1], insert}}).state);
            steps.push(capture(state), capture(finish(make(state.doc))));
            if (mode === 'shifted packed rows') {
                function packed(s) {
                    for (let n = syntaxTree(s).resolveInner(s.doc.toString().indexOf('unique') + 1, -1); n; n = n.parent)
                        if (n.name === 'Block') return [n.context.buffer, n.index];
                }
                const [a, i] = packed(original), [b, j] = packed(state);
                assert.equal(a, b); assert.equal(i, j);
            }
            if (mode === 'repeat') {
                function large(tree, found = new Set()) {
                    if (tree.children) {
                        if (tree.type.isAnonymous && tree.length > 8192) found.add(tree);
                        tree.children.forEach(c => large(c, found));
                    }
                    return found;
                }
                const old = large(syntaxTree(original));
                assert([...large(syntaxTree(state))].some(t => old.has(t)));
                // TreeCursor.iterate skips anonymous nodes in common 1.5.7.
                const lastOld = Math.max(...before[0][3].map(([id,n]) => id+n-1));
                assert(steps[2][0][3].every(([id]) => id > lastOld));
            }
        }
        assert.deepEqual(capture(original), before);
        console.log(JSON.stringify({mode, template, repeated, count, change, steps}));
    }
} finally { rmSync(dir, {recursive: true, force: true}); }
