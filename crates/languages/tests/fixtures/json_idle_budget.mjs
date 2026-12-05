// Run in Chromium with capture_browser_fixture.mjs (package @codemirror/lang-json),
// or copy this file alongside the SHA-512-verified node_modules and run it in Node.
// Both use the stock ParseWorker and ParseContext. The clock controls branches,
// not measured parse speed. Node supplies a minimal view host, not browser layout.
const browser = typeof document !== 'undefined';
const check = (ok, reason) => { if (!ok) throw Error(reason); };
const queued = new Map(), idle = new Map();
const timers = [setTimeout, clearTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback];
const realNow = Date.now;
let clock = 1, tick = 0, next = 1_000_000_000, input = false;
let sample = null, limit = null, phase = null;
Date.now = () => (clock += tick);
if (!browser) Object.defineProperty(navigator, 'scheduling', {value: {isInputPending: () => input}, configurable: true});
check(navigator.scheduling?.isInputPending, 'missing input API');
const realPending = navigator.scheduling.isInputPending;
navigator.scheduling.isInputPending = () => input;
// Leave non-worker browser timers alone. Node has no real view timers.
globalThis.setTimeout = (fn, ms, ...args) => {
    if (ms !== (browser ? 100 : 500)) return timers[0].call(globalThis, fn, ms, ...args);
    queued.set(++next, () => fn(...args));
    return next;
};
globalThis.clearTimeout = key => { if (!queued.delete(key)) timers[1].call(globalThis, key); };
if (browser) {
    globalThis.requestIdleCallback = (fn, {timeout}) => {
        check(timeout === 400, 'unexpected idle timeout');
        idle.set(++next, fn);
        return next;
    };
    globalThis.cancelIdleCallback = key => { if (!idle.delete(key)) timers[3].call(globalThis, key); };
}
const {json} = await import('@codemirror/lang-json');
const {Language, ParseContext, syntaxTree} = await import('@codemirror/language');
const {EditorState} = await import('@codemirror/state');
const {EditorView, ViewPlugin} = await import('@codemirror/view');
const doc = '[0,1,2]';
const extension = json();
const originals = Object.fromEntries(['startParse', 'work', 'takeTree'].map(key => [key, ParseContext.prototype[key]]));
ParseContext.prototype.startParse = function () {
    const parse = originals.startParse.call(this);
    const {advance, stopAt} = parse;
    parse.advance = function () {
        const before = this.parsedPos, stop = this.stoppedAt;
        const tree = advance.call(this);
        if (sample) {
            sample[phase].push([before, this.parsedPos, stop, tree?.length ?? null]);
            if (phase === 'flush') clock += 7;
            if (phase === 'work' && sample.work.length === limit?.steps) {
                clock += limit.elapsed;
                input = limit.input;
            }
        }
        return tree;
    };
    parse.stopAt = function (at) {
        if (sample) sample.stops.push([phase, this.stoppedAt, at]);
        return stopAt.call(this, at);
    };
    return parse;
};
ParseContext.prototype.work = function (until, target) {
    const old = phase;
    phase = 'work';
    try {
        const done = originals.work.call(this, until, target);
        if (sample) {
            sample.done = Boolean(done);
            sample.target = Math.min(target ?? this.state.doc.length, this.state.doc.length);
            sample.frontier = this.parse ? [this.parse.parsedPos, this.parse.stoppedAt] : null;
        }
        return done;
    } finally { phase = old; }
};
ParseContext.prototype.takeTree = function () {
    const old = phase;
    phase = 'flush';
    try { return originals.takeTree.call(this); }
    finally { phase = old; }
};
function pop(queue) {
    check(queue.size === 1, `expected one callback, got ${queue.size}`);
    const [key, callback] = queue.entries().next().value;
    queue.delete(key);
    callback({timeRemaining: () => 50});
}
function create(state, onPublication) {
    if (browser) {
        const view = new EditorView({state, parent: document.body});
        const worker = view.plugins.find(x => x.value?.constructor.name === 'ParseWorker')?.value;
        check(worker && view.viewport.to === doc.length, 'expected stock worker and whole short viewport');
        return {view, worker, destroy: () => view.destroy()};
    }
    const view = {state, viewport: {from: 0, to: doc.length}, hasFocus: false, dispatch(spec) {
        const tr = this.state.update(spec);
        this.state = tr.state;
        onPublication(tr);
        worker.update({view: this, docChanged: tr.docChanged, selectionSet: !!tr.selection});
    }};
    const plugins = Object.values(state.config.facets).flat()
        .map(provider => provider.value?.plugin).filter(plugin => plugin instanceof ViewPlugin);
    check(plugins.length === 1, 'expected stock ParseWorker extension');
    const worker = plugins[0].create(view);
    check(worker.constructor.name === 'ParseWorker', 'expected stock ParseWorker instance');
    return {view, worker, destroy: () => worker.destroy()};
}
function trace(name) {
    return {name, target: null, done: null, frontier: null, work: [], flush: [], stops: []};
}
function coverage(cx) {
    return [cx.treeLen, cx.tree.length, cx.fragments[0]?.to ?? null, cx.parse?.parsedPos ?? null];
}
const rows = [];
try {
    for (const [name, elapsed, pending] of [['slice', 101, false], ['input', 0, true], ['chunk', 3000, false]]) {
        clock = 1;
        let publications = 0;
        const count = tr => { if (tr.effects.some(effect => effect.is(Language.setState))) publications++; };
        tick = 21; // Give initial sync work one live advance and let stock takeTree finish the prefix.
        const state = EditorState.create({doc, extensions: browser ? [extension,
            EditorView.updateListener.of(update => update.transactions.forEach(count))] : extension});
        tick = 0;
        const {view, worker, destroy} = create(state, count);
        try {
            sample = trace(name);
            sample.before = coverage(state.field(Language.state).context);
            limit = {steps: 3, elapsed, input: pending};
            const start = clock;
            pop(queued);
            if (browser) pop(idle);
            sample.after = coverage(view.state.field(Language.state).context);
            sample.stateTree = syntaxTree(view.state).length;
            sample.publications = publications;
            sample.pending = worker.isWorking();
            sample.chunkLeft = worker.chunkBudget;
            sample.clockElapsed = clock - start;
            rows.push(sample);
            if (name === 'chunk' && sample.pending) {
                // Dispatch can queue one more callback while the viewport is
                // still uncovered. The exhausted worker must do no work in it.
                const before = publications;
                sample = trace('after chunk');
                pop(queued);
                if (browser) pop(idle);
                sample.publications = publications - before;
                sample.pending = worker.isWorking();
                sample.chunkLeft = worker.chunkBudget;
                rows.push(sample);
            }
        } finally {
            sample = limit = null;
            input = false;
            destroy();
        }
    }
    for (const stop of [2, 3, 5]) {
        sample = trace(`stop ${stop}`);
        const state = EditorState.create({doc});
        const cx = ParseContext.create(extension.language.parser, state, {from: 0, to: doc.length});
        cx.work(() => sample.work.length === 3, stop);
        cx.takeTree();
        sample.after = coverage(cx);
        rows.push(sample);
    }
} finally {
    Object.assign(ParseContext.prototype, originals);
    Date.now = realNow;
    navigator.scheduling.isInputPending = realPending;
    [globalThis.setTimeout, globalThis.clearTimeout, globalThis.requestIdleCallback, globalThis.cancelIdleCallback] = timers;
}
const lines = rows.map(row => JSON.stringify(row));
if (browser) globalThis.nativeSupport = lines;
else console.log(lines.join('\n'));
