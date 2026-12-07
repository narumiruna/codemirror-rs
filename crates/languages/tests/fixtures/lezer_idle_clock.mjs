// node crates/languages/tests/fixtures/lezer_idle_clock.mjs <offline-archive-root> [--xml | --yaml | --go | --cpp | --wast | --rust | --json]
// The pinned worker, LR parser and state transactions are real. The host
// controls timer delivery, focus, viewport and time; it does not model layout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const flag = process.argv[3];
const kind = flag?.slice(2) ?? 'lezer';
assert.ok(flag === undefined || ['--xml', '--yaml', '--go', '--cpp', '--wast', '--rust', '--json'].includes(flag));
assert.equal(process.argv.length, flag ? 4 : 3);
const xml = kind === 'xml', yaml = kind === 'yaml', go = kind === 'go', cpp = kind === 'cpp';
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-lr-clock.'));
try {
    const timers = new Map(), idles = new Map();
    let clock = 0, tick = 0, id = 0, sample, phase, useInput = false;
    Date.now = () => (clock += tick);
    // The package detects the API at module initialization. Load its verified
    // bundle twice, with different module URLs, to exercise both host modes.
    Object.defineProperty(globalThis, 'navigator', {value: {get scheduling() {
        return useInput ? {isInputPending() {
            sample.inputChecks++;
            return sample.rounds === sample.pendingAt;
        }} : undefined;
    }}});
    globalThis.setTimeout = (fn, ms) => {
        assert.equal(ms, 100);
        timers.set(++id, fn);
        return id;
    };
    globalThis.clearTimeout = key => timers.delete(key);
    globalThis.requestIdleCallback = (fn, {timeout}) => {
        assert.equal(timeout, 400);
        idles.set(++id, fn);
        return id;
    };
    globalThis.cancelIdleCallback = key => idles.delete(key);

    // Use a separate verified module graph for each input API mode.
    for (const mode of ['deadline', 'input']) {
        useInput = mode === 'input';
        clock = 0; // Independent virtual host per mode.
        const modules = pinnedModules(resolve(process.argv[2]), join(scratch, mode), {offline: true});
        const pin = await modules.load(`@codemirror/lang-${kind}`);
        const language = pin[`${kind}Language`];
        const fresh = () => xml ? pin.xml({autoCloseTags: false}) : pin[kind]();
        const {Language, ParseContext, syntaxTree, syntaxTreeAvailable} = await modules.load('@codemirror/language');
        const {Compartment, EditorState, Text} = await modules.load('@codemirror/state');
        const {ViewPlugin} = await modules.load('@codemirror/view');
        if (!useInput) {
            for (const name of [...modules.installed.keys()].sort()) {
                const {version, integrity} = modules.pins.get(name);
                console.error(`${name}@${version} ${integrity}`);
            }
        }
        const {startParse, work, takeTree} = ParseContext.prototype;
        ParseContext.prototype.startParse = function () {
            const parse = startParse.call(this);
            const {advance} = parse;
            parse.advance = function () {
                const tree = advance.call(this);
                if (sample && phase === 'work') clock += sample.costs[sample.rounds++] ?? 1000;
                if (sample && phase === 'close') {
                    sample.closeRounds++;
                    clock += 7; // Distinguish elapsed host time from the charged time.
                }
                return tree;
            };
            return parse;
        };
        ParseContext.prototype.work = function (until, target) {
            const counted = sample && typeof until === 'function';
            if (counted) {
                phase = 'work';
                sample.target = Math.min(target, this.state.doc.length);
            }
            try { return work.call(this, until, target); }
            finally { if (counted) phase = null; }
        };
        ParseContext.prototype.takeTree = function () {
            const previous = phase;
            if (sample && this.parse) sample.closeAt = this.parse.parsedPos;
            phase = 'close';
            try { return takeTree.call(this); }
            finally { phase = previous; }
        };

        const doc = yaml ? `root:\n  # lead\n  child:\n    - &a ["\ud800😀", two]\n${'    - *a\n'.repeat(12)}`
            : kind === 'json' ? `["some value abcdefgh",${'"item",'.repeat(80)}"\ud800😀"]`
            : kind === 'rust' ? `mod x { ${'fn f() {} '.repeat(80)}} // \ud800😀`
            : kind === 'wast' ? `(module ${'(func $item) '.repeat(80)}) ;; \ud800😀`
            : xml ? `<r>${'<a>xyz</a>'.repeat(80)}</r><!-- \ud800😀 -->`
            : go ? `package p\nvar raw = "abc line"\n${'var n = 1\n'.repeat(80)}// \ud800😀`
            : cpp ? `int p;\nconst char *raw = R"tag(\ud800😀\rline)tag";\n${'int n = 1;\n'.repeat(80)}`
            : `@top Main { ${'Item '.repeat(80)}}\nItem { 'x' } // \ud800😀`;
        const editAt = yaml ? 1 : xml ? 6 : go ? 14 : cpp ? 19 : 13;
        const slot = new Compartment();
        tick = 21;
        const stored = (go || cpp) ? Text.of(doc.split('\n')) : doc;
        const state = EditorState.create({doc: stored, extensions: [slot.of(fresh()),
            EditorState.transactionFilter.of(tr => {
                if (cpp && tr.effects.some(e => e.is(Language.setState))) {
                    sample.hookCalls = (sample.hookCalls ?? 0) + 1;
                    if (sample.name === 'token-exhaustion') return [];
                }
                return tr.selection?.main.head === 2 ||
                    (tr.docChanged && tr.newDoc.length > tr.startState.doc.length) ? [] : tr;
            })]});
        tick = 0;
        const view = {state, hasFocus: false, viewport: {from: 0, to: doc.length}};
        const plugin = Object.values(state.config.facets).flat()
            .map(provider => provider.value?.plugin).find(plugin => plugin instanceof ViewPlugin);
        let worker = plugin.create(view);
        assert.equal(worker.constructor.name, 'ParseWorker');
        function dispatch(spec) {
            const tr = view.state.update(spec);
            view.state = tr.state;
            if (sample && tr.effects.some(e => e.is(Language.setState))) sample.publications++;
            if (view.state.field(Language.state, false)) {
                if (worker) worker.update({view, docChanged: tr.docChanged, selectionSet: !!tr.selection});
                else worker = plugin.create(view);
            } else if (worker) {
                worker.destroy();
                worker = null;
            }
            return {changed: tr.docChanged, selected: !!tr.selection,
                ...((go || cpp) && tr.docChanged ? {accepted: tr.newDoc.sliceString(editAt, editAt + 3)} : {})};
        }
        view.dispatch = dispatch;
        function focus(focused) {
            view.hasFocus = focused;
            worker.update({view, docChanged: false, selectionSet: false});
        }
        function pop(queue, ...args) {
            assert.equal(queue.size, 1);
            const [key, callback] = queue.entries().next().value;
            queue.delete(key);
            callback(...args);
        }
        function record(name, extra = {}) {
            const cx = view.state.field(Language.state, false)?.context;
            const readiness = yaml ? {
                atCoverage: cx ? !!syntaxTreeAvailable(view.state, cx.treeLen) : false,
                pastCoverage: cx ? !!syntaxTreeAvailable(view.state, cx.treeLen + 1) : false,
                atEof: !!syntaxTreeAvailable(view.state),
                ...(extra.publications ? {tree: syntaxTree(view.state).toString()} : {}),
            } : {};
            const tokens = [];
            const tokenProbe = name === 'token-exhaustion';
            if (tokenProbe) syntaxTree(view.state).iterate({enter(node) {
                if (['RawString', 'String', 'VarDecl', ';'].includes(node.name) && node.from < 44) {
                    tokens.push([node.name, node.from, node.to]);
                }
            }});
            console.log(JSON.stringify({mode, name, ...extra, ...readiness,
                ...(tokenProbe ? {tokens} : {}), focused: view.hasFocus,
                coverage: cx?.treeLen ?? null, treeEnd: syntaxTree(view.state).length,
                frontier: cx?.parse?.parsedPos ?? null, remaining: worker?.chunkBudget ?? null,
                windowEnd: worker?.chunkEnd ?? null, queued: worker?.isWorking() ?? false}));
        }
        function wake(name, now, costs, deadline = null, pendingAt = null) {
            assert.ok(clock <= now);
            clock = now;
            sample = {name, now, costs, deadline, pendingAt, target: null, rounds: 0, closeAt: null,
                closeRounds: 0, deadlineReads: 0, inputChecks: 0, publications: 0};
            pop(timers);
            pop(idles, deadline == null ? undefined : {timeRemaining() {
                sample.deadlineReads++;
                return deadline;
            }});
            record(name, {...sample, elapsed: clock - now});
            sample = null;
        }
        if (!useInput) {
            record('mount');
            wake('deadline-margin', 1000, [20, 20, 1], 45);
            wake('deadline-floor', 1100, [25, 1], 7);
            wake('exhaustion', 1200, [2933], 1000);
            wake('followup-blocked', 4200, []);
            record('blurred-selection', dispatch({selection: {anchor: 1}}));
            wake('blurred-blocked', 4300, []);
            focus(true);
            record('filtered-selection', dispatch({selection: {anchor: 2}}));
            record('filtered-edit', dispatch({changes: {from: 0, insert: ' '}}));
            wake('filtered-blocked', 4400, []);
            record('focused-selection', dispatch({selection: {anchor: 3}}));
            wake('selection-spends-bonus', 4500, [49, 1, 1]);
            wake('at-window-end', 31000, []);
            focus(false);
            wake('expired-blurred-blocked', 31001, []);
            focus(true);
            wake('renewed', 31002, [50, 50, 1]);
            tick = 21;
            record('focused-edit-and-selection', dispatch({changes: {from: editAt, to: editAt + 1, insert: xml ? 'w' : 'x'}, selection: {anchor: 4}}));
            tick = 0;
            wake('last-ms-after-combined-update', 31500, [2948]);
            wake('spend-last-ms', 35000, [1, 1]);
            tick = 21;
            record('focused-edit-only', dispatch({changes: {from: editAt + 1, to: editAt + 2, insert: xml ? 'v' : 'y'}}));
            tick = 0;
            wake('edit-spends-bonus', 35500, [0, 49, 1]);
            tick = 21;
            dispatch({effects: slot.reconfigure(language.configure({}).extension)});
            tick = 0;
            wake('replacement-blocked', 36000, []);
            dispatch({effects: slot.reconfigure([])});
            record('detached');
            view.hasFocus = false;
            tick = 21;
            dispatch({effects: slot.reconfigure(fresh())});
            tick = 0;
            wake('reattached-blurred', 36500, [101]);
            wake('expired-blurred-keeps-balance', 66501, [101]);
            wake('expired-blurred-exhaustion', 66700, [2798]);
            if (yaml) {
                focus(true);
                wake('staged-to-eof', 69600, Array(96).fill(0));
            }
        } else {
            wake('input-interrupt', 1000, [0, 0, 0], 7, 3);
            wake('input-ignores-deadline', 1100, [50, 50, 1], 7);
            if (yaml) wake('resumed-eof', 1300, Array(96).fill(0), 7);
            if (go || cpp) wake('token-exhaustion', 1300, [...Array(go ? 4 : 10).fill(0), 2899], 7);
            if (cpp) {
                focus(true);
                record('hook-selection', dispatch({selection: {anchor: 1}}));
            }
        }
        worker.destroy();
        assert.equal(timers.size + idles.size, 0);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
