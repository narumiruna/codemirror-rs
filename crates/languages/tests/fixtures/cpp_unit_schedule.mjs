// Use capture_browser_fixture.mjs, @codemirror/lang-cpp 6.0.3 and capture_static_browser_driver.mjs.
import {cpp, cppLanguage} from '@codemirror/lang-cpp';
import {DocInput, Language, ParseContext, defineLanguageFacet, languageDataProp,
    syntaxParserRunning, syntaxTree} from '@codemirror/language';
import {Compartment, EditorState, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {NodeProp, Tree} from '@lezer/common';

const check = (condition, message) => { if (!condition) throw Error(message); };
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const slot = new Compartment();
const captures = [], calls = [], transactions = [];
const EDIT_TICK = 21;
const queued = new Map(), deadlines = new Map();
const timers = [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback];
const now = Date.now;
const work = ParseContext.prototype.work;
const pending = navigator.scheduling?.isInputPending;
check(pending, 'Chromium must expose isInputPending');
let id = 1_000_000_000, clock = 0, editTick = 0, interrupt = false;
// Control wake delivery and the clock. Do not replace the parser or layout.
Date.now = () => (clock += editTick);
window.setTimeout = (fn, wait, ...args) => {
    if (wait !== 100) return timers[0].call(window, fn, wait, ...args);
    queued.set(++id, () => fn(...args));
    return id;
};
window.clearTimeout = key => { if (!queued.delete(key)) timers[1].call(window, key); };
window.requestIdleCallback = (fn, options) => {
    check(options.timeout === 400, 'worker idle timeout');
    deadlines.set(++id, fn);
    return id;
};
window.cancelIdleCallback = key => { if (!deadlines.delete(key)) timers[3].call(window, key); };
navigator.scheduling.isInputPending = () => interrupt;
ParseContext.prototype.work = function (until, target) {
    const done = work.call(this, until, target);
    calls.push([typeof until === 'function' ? 'idle' : 'state', target ?? null, Boolean(done)]);
    return done;
};

const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
async function scroll(view, top) {
    view.scrollDOM.scrollTop = top;
    view.scrollDOM.dispatchEvent(new Event('scroll'));
    await frame();
    await frame();
}
const context = view => view.state.field(Language.state, false)?.context;
const errorOffset = func => {
    try { func(); } catch (error) {
        const match = /^No parse at (\d+)$/.exec(error.message);
        if (error instanceof SyntaxError && match) return Number(match[1]);
        throw error;
    }
    throw Error('expected a strict parse error');
};
const theme = EditorView.theme({'&': {height: '120px'}, '.cm-scroller': {overflow: 'auto', lineHeight: '20px'}});
const separator = EditorState.lineSeparator.of('::');
const observe = EditorView.updateListener.of(update => {
    for (const tr of update.transactions) transactions.push([tr.docChanged, tr.effects.length,
        tr.effects.some(effect => effect.is(Language.setState)), tr.annotation(Transaction.addToHistory) ?? null]);
});
function sample(view, step, extra = {}) {
    check(view.hasFocus, `focus: ${step}`);
    check(queued.size <= 1 && deadlines.size === 0, 'only one wake can be pending');
    check(syntaxParserRunning(view) === (queued.size !== 0), 'working flag');
    captures.push({step, viewport: [view.viewport.from, view.viewport.to],
        visible: view.visibleRanges.map(({from, to}) => [from, to]), len: view.state.doc.length,
        covered: context(view)?.treeLen ?? null, treeEnd: syntaxTree(view.state).length,
        pending: queued.size === 1, work: calls.splice(0), transactions: transactions.splice(0), ...extra});
}
function* trees(tree) {
    yield tree;
    for (const child of tree.children) if (child instanceof Tree) yield* trees(child);
}
function stopped(view, cutoff, fragments) {
    const {parser} = context(view);
    const old = new Set(fragments.flatMap(fragment => [...trees(fragment.tree)]));
    const stops = [[], fragments].map(reuse => {
        const parse = parser.startParse(new DocInput(view.state.doc), reuse);
        parse.stopAt(cutoff);
        for (let advances = 1; advances <= 100_000; advances++) {
            const tree = parse.advance();
            if (tree) return {end: tree.length, advances, shared: [...trees(tree)].filter(t => old.has(t)).length};
        }
        throw Error('fragment probe exceeded advance limit');
    });
    return {fragments: fragments.map(({from, to, offset}) => [from, to, offset]), cold: stops[0], mapped: stops[1]};
}
function armIdle() {
    check(queued.size === 1, 'expected one queued wake');
    const [key, fn] = queued.entries().next().value;
    queued.delete(key);
    fn();
    check(deadlines.size === 1, 'expected idle callback');
}
function deliver() {
    armIdle();
    const [idle, callback] = deadlines.entries().next().value;
    deadlines.delete(idle);
    callback({timeRemaining: () => 50});
}

async function stock() {
    const doc = Text.of(['int p;', ...Array(2800).fill(`const char *s = R"tag(\ud800😀\r${'x'.repeat(68)})tag";`), 'int tail = 1;', '']);
    const view = new EditorView({doc, parent: document.body, extensions: [slot.of(cpp()), theme, separator, observe]});
    try {
        view.focus();
        await scroll(view, 0);
        check(view.hasFocus, 'focused stock view');
        sample(view, 'mount');
        await scroll(view, 5000);
        sample(view, 'scroll while pending');
        interrupt = true;
        deliver();
        sample(view, 'interrupted');
        interrupt = false;
        deliver();
        sample(view, 'visible');
        deliver();
        sample(view, 'ahead');
        await scroll(view, 10000);
        sample(view, 'scroll within coverage');
        await scroll(view, 0);
        sample(view, 'back to covered lookahead');
        view.dispatch({selection: {anchor: 1}});
        sample(view, 'accepted selection');
        deliver();
        sample(view, 'already covered');
        await scroll(view, 10000);
        sample(view, 'before edit');
        const old = view.state, retained = syntaxTree(old), oldEnd = retained.length;
        const insert = '// added \ud801\r';
        editTick = EDIT_TICK;
        view.dispatch({changes: {from: 0, insert: Text.of([insert, ''])}});
        editTick = 0;
        sample(view, 'accepted edit', {insert: units(insert + '\n'), stop: stopped(view, context(view).treeLen, [])});
        const probe = stopped(view, view.viewport.to, context(view).fragments);
        deliver();
        sample(view, 'edited visible', {stop: probe});
        deliver();
        sample(view, 'edited ahead');
        await scroll(view, 55000);
        sample(view, 'scroll beyond coverage');
        deliver();
        sample(view, 'near eof');
        editTick = EDIT_TICK;
        view.dispatch({changes: {from: 16, to: 17, insert: 'q'}});
        editTick = 0;
        sample(view, 'edit before detach');
        armIdle();
        view.dispatch({effects: slot.reconfigure([])});
        sample(view, 'detach');
        check(old.doc === doc && syntaxTree(old) === retained && retained.length === oldEnd, 'retained stock snapshot');
    } finally {
        view.destroy();
    }
}

async function configured(tick) {
    const marker = new NodeProp(), facet = defineLanguageFacet();
    const lang = cppLanguage.configure({props: [marker.add({Program: 42}),
        languageDataProp.add({Program: facet})]}, 'configured-cpp');
    const head = 'int p;';
    const line = 'const char *raw = R"tag('.padEnd(2999 - head.length - 1, 'x') + '😀\ud800\r)tag";';
    const doc = Text.of([head, line, 'const char *tail = "' + 'y'.repeat(1200) + '";', '']);
    const prefixSource = state => {
        const tree = syntaxTree(state);
        return {marker: tree.type.prop(marker), top: tree.type.name, data: state.languageDataAt('probe', 2),
            children: Array.from(tree.topNode.getChildren('Declaration'), n => [n.from, n.to])};
    };
    const rewrite = EditorState.transactionFilter.of(tr => tr.docChanged ? [{changes: {from: 4, to: 5, insert: 'p'}}] : tr);
    const view = new EditorView({doc, parent: document.body, extensions: [lang, facet.of({probe: 'configured'}),
        theme, separator, observe, rewrite]});
    try {
        view.focus();
        await scroll(view, 0);
        const old = view.state, retained = syntaxTree(old);
        if (tick === EDIT_TICK) sample(view, 'configured mount', prefixSource(old));
        else check(calls.splice(0).length === 1, 'same initial pass at the other clock rate');
        editTick = tick;
        view.dispatch({changes: {from: 4, to: 5, insert: 'draft'}});
        editTick = 0;
        check(old.doc === doc && syntaxTree(old) === retained, 'retained configured snapshot');
        sample(view, tick === EDIT_TICK ? 'configured rewrite' : 'configured slower clock',
            {tick, accepted: view.state.doc.sliceString(0, head.length), ...prefixSource(view.state)});
    } finally {
        view.destroy();
    }
}

async function strictErrors() {
    const lang = cppLanguage.configure({strict: true});
    const doc = Text.of(['int p;', '']);
    const bad = Text.of(['int p;', '@']);
    const install = errorOffset(() => EditorState.create({doc: bad, extensions: lang}));
    const view = new EditorView({doc, parent: document.body, extensions: [lang, theme, separator, observe]});
    try {
        view.focus();
        await scroll(view, 0);
        const state = view.state;
        const edit = errorOffset(() => view.dispatch({changes: {from: doc.length, insert: '@'}}));
        check(view.state === state, 'strict browser rejected edit');
        sample(view, 'strict errors', {install, edit});
    } finally {
        view.destroy();
    }
}

try {
    await stock();
    await configured(EDIT_TICK);
    await configured(11);
    await strictErrors();
    globalThis.nativeSupport = captures.map(row => JSON.stringify(row));
} finally {
    navigator.scheduling.isInputPending = pending;
    ParseContext.prototype.work = work;
    Date.now = now;
    [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback] = timers;
}
