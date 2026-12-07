// node json_timed_private.mjs <offline archive root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const dir = mkdtempSync(join(tmpdir(), 'json-timed-'));
const savedNow = Date.now;
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {json, jsonLanguage, jsonParseLinter} = await load('@codemirror/lang-json');
    const {Language, ensureSyntaxTree, foldable, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    let now = 0, tick = 0;
    Date.now = () => now += tick;
    const context = s => s.field(Language.state).context;
    function tree(t, coverage) {
        let count = 0, hash = 2166136261;
        t.iterate({enter(n) {
            count++;
            for (const v of [n.type.id, n.from, n.to]) hash = Math.imul(hash ^ v, 16777619);
        }});
        return [coverage, t.length, count, hash >>> 0];
    }
    const sample = s => tree(syntaxTree(s), context(s).treeLen);
    const doc = '[' + '{"x":"\ud800😀"},\n'.repeat(350) + 'null]';
    for (const ms of [0, 1, 21]) for (const mode of ['pending', 'staged', 'complete']) {
        tick = ms;
        let stripped = 0;
        const s = EditorState.create({doc, extensions: [json(), EditorState.transactionFilter.of(tr => {
            if (!tr.effects.some(e => e.is(Language.setState))) return tr;
            stripped++;
            return {};
        })]});
        const cx = context(s), old = syntaxTree(s), initial = sample(s);
        tick = 0;
        const target = mode === 'staged' ? 3801 : doc.length;
        let first = 0, second = 0;
        assert.equal(cx.work(() => ++first === 40, target), false);
        // Suspend the same parse twice. A document edit calls takeTree on this
        // old context *after* saving its fragments for the new context.
        const done = cx.work(() => { second++; return mode === 'pending' && cx.parse.parsedPos >= 3681; }, target);
        if (done) second++; // work returns before checking the clock on the final round
        const ready = done ? tree(cx.tree, cx.treeLen) : null;
        assert.equal(syntaxTree(s), old);
        const before = s.update({selection: {anchor: 2}}).state;
        const beforeTree = sample(before);
        tick = ms;
        const changed = s.update({changes: {from: doc.length - 5, to: doc.length - 1, insert: '33'}}).state;
        const selected = s.update({selection: {anchor: 3}}).state;
        const f = s.field(Language.state);
        const filtered = s.update({effects: Language.setState.of(new f.constructor(cx))}).state;
        assert.equal(stripped, 1);
        assert.equal(old, syntaxTree(s));
        console.log(JSON.stringify({ms, mode, initial, first, second, ready, before: beforeTree,
            beforeSame: syntaxTree(before) === old, changed: sample(changed), selected: sample(selected),
            filtered: sample(filtered), adopted: syntaxTree(selected) === cx.tree}));
    }
    // A larger target in the second work call cannot raise an existing stopAt.
    // If the first stopped tree is too short, work starts its next parse without a stop.
    tick = 21;
    const s = EditorState.create({doc, extensions: json()});
    const cx = context(s);
    assert.equal(cx.work(() => true, 60), false);
    tick = 0;
    const result = ensureSyntaxTree(s, 120, Infinity);
    console.log(JSON.stringify({mode: 'raise', ready: tree(result, cx.treeLen), eof: syntaxTreeAvailable(s, doc.length)}));

    {
        const {setDiagnostics, forEachDiagnostic} = await load('@codemirror/lint');
        const source = '[\n' + ' 0,\n'.repeat(820) + '[\n"\ud800😀"\n],\n?]';
        const state = EditorState.create({doc: source, extensions: json()});
        const line = state.doc.lineAt(source.lastIndexOf('['));
        const fold = s => foldable(s, line.from, line.to) ?? null;
        const before = fold(state), old = syntaxTree(state);
        ensureSyntaxTree(state, source.length, Infinity);
        assert.equal(syntaxTree(state), old);
        assert.equal(fold(state), before);
        const diagnostics = jsonParseLinter()({state});
        const published = state.update(setDiagnostics(state, diagnostics)).state;
        const points = [];
        forEachDiagnostic(published, (d, from, to) => points.push({from, to, message: Array.from({length: d.message.length}, (_, i) => d.message.charCodeAt(i))}));
        console.log(JSON.stringify({mode: 'services', before, after: fold(published), points}));
    }

    // Run the actual ParseWorker with fixed viewport and deadlines as a
    // control for the layout-dependent replacement decision in Chromium.
    {
        const {Compartment} = await load('@codemirror/state');
        const {ViewPlugin} = await load('@codemirror/view');
        const {setTimeout: schedule, clearTimeout: cancel} = globalThis;
        try {
            let wake;
            globalThis.setTimeout = fn => { wake = fn; return 1; };
            globalThis.clearTimeout = () => { wake = null; };
            tick = 0;
            for (const end of [64, doc.length]) {
                const slot = new Compartment();
                const state = EditorState.create({doc, extensions: slot.of(json())});
                const view = {state, hasFocus: false, viewport: {from: 0, to: end}, dispatch(spec) {
                    const tr = this.state.update(spec);
                    this.state = tr.state;
                    worker.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
                }};
                const plugin = Object.values(state.config.facets).flat().map(p => p.value?.plugin).find(p => p instanceof ViewPlugin);
                const worker = plugin.create(view);
                for (let i = 0; worker.isWorking() && i < 3; i++) wake();
                assert.equal(worker.isWorking(), false);
                assert.equal(syntaxTreeAvailable(view.state, doc.length), true);
                view.dispatch({effects: slot.reconfigure(jsonLanguage.configure({}).extension)});
                const queued = worker.isWorking(), coverage = context(view.state).treeLen;
                view.dispatch({selection: {anchor: 3}});
                console.log(JSON.stringify({mode: 'replace', end, coverage, queued, selectionQueued: worker.isWorking()}));
                worker.destroy();
            }
        } finally { globalThis.setTimeout = schedule; globalThis.clearTimeout = cancel; }
    }

    const strict = jsonLanguage.configure({strict: true});
    function strictResult(f) {
        try { return {ok: f()}; }
        catch (e) {
            assert.equal(e.name, 'SyntaxError');
            return {error: Number(/^No parse at (\d+)$/.exec(e.message)[1])};
        }
    }
    tick = 21;
    {
        const s = EditorState.create({doc: '["abc",!]', extensions: strict});
        const cx = context(s), old = syntaxTree(s);
        let first = 0;
        assert.equal(cx.work(() => { first++; return cx.parse.parsedPos === 7; }, s.doc.length), false);
        const repair = () => strictResult(() => sample(s.update({changes: {from: 7, to: 8, insert: '0'}}).state));
        const flush = repair();
        const retry = strictResult(() => ensureSyntaxTree(s, s.doc.length, Infinity)?.length);
        const again = repair();
        assert.equal(old, syntaxTree(s));
        console.log(JSON.stringify({mode: 'strict-flush', first, flush, retry, again}));
    }
    for (const ms of [0, 20, 21]) {
        tick = ms;
        const create = doc => EditorState.create({doc, extensions: strict});
        const probe = doc => strictResult(() => sample(create(doc)));
        const closed = probe('[0,1,2]'), crossed = probe('"' + 'x'.repeat(3500) + '"'), invalid = probe('["😀",!]');
        // A completed value can close at stopAt before an invalid token. Ensure
        // at EOF restarts from fragments and the error must not alter the publication.
        const valid = '0' + ' '.repeat(3400);
        const state = create(valid), old = syntaxTree(state);
        const edit = strictResult(() => sample(state.update({changes: {from: 1, insert: '!'}}).state));
        const bad = create(valid + '!');
        const restart = strictResult(() => tree(ensureSyntaxTree(bad, bad.doc.length, Infinity), context(bad).treeLen));
        // The failed live parse stays in the old ParseContext. changes() calls
        // takeTree before even a repair can replace the input.
        const retry = strictResult(() => ensureSyntaxTree(bad, bad.doc.length, Infinity)?.length);
        const repair = strictResult(() => sample(bad.update({changes: {from: bad.doc.length - 1, to: bad.doc.length}}).state));
        assert.equal(syntaxTree(state), old);
        console.log(JSON.stringify({mode: 'strict', ms, closed, crossed, invalid, edit, restart, retry, repair, retained: sample(state)}));
    }
} finally {
    Date.now = savedNow;
    rmSync(dir, {recursive: true, force: true});
}
