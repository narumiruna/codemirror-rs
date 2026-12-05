// node crates/languages/tests/fixtures/json_idle_clock.mjs <archive-root> <timer|deadline|input>
// Drive the unmodified stock ParseWorker and JSON LR parser. This host supplies
// accepted transactions, viewport, focus, timers and synthetic time, not layout.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 4, 'supply the local archive root and mode');
const mode = process.argv[3];
assert.ok(['timer', 'deadline', 'input'].includes(mode));
const scratch = mkdtempSync(join(tmpdir(), 'codemirror-json-idle-clock.'));
try {
    const pins = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const timers = new Map(), idles = new Map();
    let key = 0, clock = 0, tick = 0, sample, pending;
    Date.now = () => (clock += tick);
    const scheduling = mode === 'input' ? {isInputPending() {
        sample.inputChecks++;
        return pending;
    }} : undefined;
    Object.defineProperty(globalThis, 'navigator', {value: {scheduling}, configurable: true});
    globalThis.setTimeout = (fn, ms) => {
        assert.equal(ms, mode === 'timer' ? 500 : 100);
        timers.set(++key, fn);
        return key;
    };
    globalThis.clearTimeout = id => timers.delete(id);
    if (mode !== 'timer') {
        globalThis.requestIdleCallback = (fn, {timeout}) => {
            assert.equal(timeout, 400);
            idles.set(++key, fn);
            return key;
        };
        globalThis.cancelIdleCallback = id => idles.delete(id);
    }
    const {json} = await pins.load('@codemirror/lang-json');
    const {Language, ParseContext, syntaxTree} = await pins.load('@codemirror/language');
    const {EditorState} = await pins.load('@codemirror/state');
    const {ViewPlugin} = await pins.load('@codemirror/view');
    for (const name of [...pins.installed.keys()].sort()) {
        const {version, integrity} = pins.pins.get(name);
        console.error(`${name}@${version} ${integrity}`);
    }

    const {startParse, work, takeTree} = ParseContext.prototype;
    let phase;
    ParseContext.prototype.startParse = function () {
        const parse = startParse.call(this);
        const {advance} = parse;
        parse.advance = function () {
            const tree = advance.call(this);
            if (sample && phase === 'work') {
                clock += sample.costs[sample.rounds++] ?? 1000;
                pending = sample.rounds === sample.pendingAt;
            } else if (sample && phase === 'flush') {
                sample.closeRounds++;
                clock += 7;
            }
            return tree;
        };
        return parse;
    };
    ParseContext.prototype.work = function (until, target) {
        phase = 'work';
        if (sample) sample.target = Math.min(target, this.state.doc.length);
        try { return work.call(this, until, target); }
        finally { phase = null; }
    };
    ParseContext.prototype.takeTree = function () {
        const prev = phase;
        phase = 'flush';
        try { return takeTree.call(this); }
        finally { phase = prev; }
    };

    const doc = '[0,1,2,3,4,5,6,7,8,9]';
    function create() {
        tick = 21; // Stock initialization stops after one advance, then closes.
        const state = EditorState.create({doc, extensions: [json(),
            EditorState.transactionFilter.of(tr => tr.selection?.main.head === 2 ? [] : tr)]});
        tick = 0;
        const view = {state, hasFocus: false, viewport: {from: 0, to: doc.length}, dispatch(spec) {
            const tr = this.state.update(spec);
            this.state = tr.state;
            if (sample && tr.effects.some(effect => effect.is(Language.setState))) sample.publications++;
            worker.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
        }};
        const plugins = Object.values(state.config.facets).flat()
            .map(provider => provider.value?.plugin).filter(plugin => plugin instanceof ViewPlugin);
        assert.equal(plugins.length, 1);
        const worker = plugins[0].create(view);
        assert.equal(worker.constructor.name, 'ParseWorker');
        assert.equal(state.field(Language.state).context.treeLen, 1);
        return {view, worker};
    }
    function pop(queue, ...args) {
        assert.equal(queue.size, 1);
        const [key, callback] = queue.entries().next().value;
        queue.delete(key);
        callback(...args);
    }
    function wake({view, worker}, name, now, costs, deadline = null, pendingAt = null) {
        assert.ok(clock <= now, `${name}: monotonic clock`);
        clock = now;
        pending = false;
        sample = {name, now, costs, deadline, pendingAt, focused: view.hasFocus, target: null,
            rounds: 0, closeRounds: 0, deadlineReads: 0, inputChecks: 0, publications: 0};
        pop(timers);
        if (mode !== 'timer') pop(idles, deadline == null ? undefined : {timeRemaining() {
            sample.deadlineReads++;
            return deadline;
        }});
        const cx = view.state.field(Language.state).context;
        Object.assign(sample, {frontier: cx.parse?.parsedPos ?? null, coverage: cx.treeLen,
            treeEnd: syntaxTree(view.state).length, remaining: worker.chunkBudget,
            windowEnd: worker.chunkEnd, elapsed: clock - now, queued: worker.isWorking()});
        console.log(JSON.stringify(sample));
        sample = null;
    }
    function report({view, worker}, focus) {
        view.hasFocus = focus;
        worker.update({view, docChanged: false, selectionSet: false});
    }

    if (mode === 'timer') {
        const host = create();
        wake(host, 'initial-exhaustion', 1000, [0, 0, 3025]);
        wake(host, 'drain', 4100, []);
        host.view.dispatch({selection: {anchor: 1}});
        wake(host, 'blurred-selection', 4200, []);
        report(host, true);
        host.view.dispatch({selection: {anchor: 2}}); // Filtered out.
        wake(host, 'focus-and-rejected-selection', 4300, []);
        host.view.dispatch({selection: {anchor: 3}});
        wake(host, 'focused-selection', 4400, [25, 1]);
        wake(host, 'at-window-end', 31000, []);
        report(host, false);
        wake(host, 'expired-blurred', 31001, []);
        report(host, true);
        wake(host, 'expired-focused', 31002, [50, 50, 1]);
        tick = 21; // Limit the synchronous state update, outside worker timing.
        host.view.dispatch({changes: {from: 19, to: 20, insert: '4'}});
        tick = 0;
        wake(host, 'focused-edit', 32000, [2948]);
        wake(host, 'last-millisecond', 35000, [1, 1]);
        host.worker.destroy();
    } else if (mode === 'deadline') {
        const host = create();
        wake(host, 'deadline-margin', 1000, [20, 20, 1], 45);
        wake(host, 'deadline-floor', 31001, [25, 1], 7);
        wake(host, 'blurred-keeps-old-pool', 31100, [2933], 1000);
        host.worker.destroy();
    } else {
        const host = create();
        wake(host, 'input-interrupt', 1000, [0, 0, 0], 7, 3);
        wake(host, 'input-api-disables-deadline', 1100, [50, 50, 1], 7);
        host.worker.destroy();
    }
    assert.equal(timers.size + idles.size, 0);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
