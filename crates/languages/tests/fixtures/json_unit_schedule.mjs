// From the repository root with the SHA512-verified npm archives available:
// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archive-root> <chrome-executable> @codemirror/lang-json crates/languages/tests/fixtures/json_unit_schedule.mjs crates/parity-tests/tests/fixtures/capture_static_browser_driver.mjs
// @codemirror/lang-json 6.0.2, @lezer/json 1.0.3, @codemirror/language 6.13.1, @codemirror/view 6.44.0.
import {json} from '@codemirror/lang-json';
import {Language, ParseContext, syntaxParserRunning, syntaxTree} from '@codemirror/language';
import {Compartment, EditorState, StateEffect, StateField, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const check = (condition, message) => { if (!condition) throw Error(message); };
const slot = new Compartment();
const line = `  {"k":"\ud800😀${'x'.repeat(86)}"},\r`;
const lines = ['[', ...Array(2800).fill(line), '  null', ']'];
const doc = Text.of(lines);
const captures = [];
const queued = new Map();
const deadlines = new Map();
const calls = [];
const publications = [];
const marker = StateEffect.define();
const effectCount = StateField.define({
    create: () => 0,
    update: (count, tr) => count + tr.effects.filter(e => e.is(marker)).length,
});
let filters = 0, extenders = 0;
const extension = [slot.of(json()), effectCount,
    EditorState.transactionFilter.of(tr => {
        if (tr.effects.some(e => e.is(Language.setState))) filters++;
        return tr;
    }),
    EditorState.transactionExtender.of(tr => {
        if (!tr.effects.some(e => e.is(Language.setState))) return null;
        extenders++;
        return {effects: marker.of(null)};
    }),
    EditorView.updateListener.of(update => {
        for (const tr of update.transactions) {
            if (!tr.effects.some(e => e.is(Language.setState))) continue;
            publications.push({docChanged: tr.docChanged, selectionSet: tr.selection !== undefined,
                effects: tr.effects.map(e => e.is(Language.setState) ? 'syntax' : e.is(marker) ? 'marker' : 'other'),
                addToHistory: tr.annotation(Transaction.addToHistory) ?? null,
                treeEnd: syntaxTree(update.state).length, startTreeEnd: syntaxTree(update.startState).length,
                markerCount: update.state.field(effectCount)});
        }
    }),
    EditorView.theme({'&': {height: '120px'}, '.cm-scroller': {overflow: 'auto', lineHeight: '20px'}}),
];
const now = Date.now;
const timers = [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback];
const work = ParseContext.prototype.work;
let id = 1_000_000_000, clock = 0, editTick = 0, interrupt = false;
Date.now = () => (clock += editTick);
// Deliver stock worker timers by hand. Layout, scrolling, parsing, and
// state updates run in Chromium. These controls are not timing measurements.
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
check(navigator.scheduling?.isInputPending, 'Chromium must expose isInputPending');
const pending = navigator.scheduling.isInputPending;
navigator.scheduling.isInputPending = () => interrupt;
ParseContext.prototype.work = function (until, target) {
    const done = work.call(this, until, target);
    if (typeof until === 'function') calls.push([target, Boolean(done)]);
    return done;
};

const editor = doc => new EditorView({doc, parent: document.body, extensions: extension});
let view = editor(doc);
const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
async function scroll(top) {
    view.scrollDOM.scrollTop = top;
    view.scrollDOM.dispatchEvent(new Event('scroll'));
    await frame();
    await frame();
}
function sample(step) {
    const context = view.state.field(Language.state, false)?.context;
    check(queued.size <= 1 && deadlines.size === 0, 'only one wake can be pending');
    check(syntaxParserRunning(view) === (queued.size === 1), 'working flag');
    captures.push({step, viewport: [view.viewport.from, view.viewport.to], len: view.state.doc.length,
        covered: context?.treeLen ?? null, treeEnd: syntaxTree(view.state).length,
        pending: queued.size === 1, work: calls.splice(0), publications: publications.splice(0),
        filters, extenders, markerCount: view.state.field(effectCount)});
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
try {
    await scroll(0);
    sample('mount');
    const mountEnd = view.viewport.to;
    const firstWake = queued.keys().next().value;
    await scroll(5000);
    check(firstWake === queued.keys().next().value, 'pending timer is not replaced');
    sample('scroll while pending');
    interrupt = true;
    deliver();
    sample('interrupted');
    interrupt = false;
    deliver();
    sample('visible');
    deliver();
    sample('ahead');
    await scroll(10000);
    sample('scroll within coverage');
    await scroll(0);
    sample('back to covered lookahead');
    view.dispatch({selection: {anchor: 1}});
    sample('accepted selection');
    deliver();
    sample('already covered');
    await scroll(10000);
    sample('before edit');
    // Interrupt the synchronous 20ms edit slice after its first parse step.
    editTick = 21;
    view.dispatch({changes: {from: 0, insert: ' \n'}});
    editTick = 0;
    sample('accepted edit');
    deliver();
    sample('edited visible');
    deliver();
    sample('edited ahead');
    await scroll(view.scrollDOM.scrollHeight);
    sample('scroll beyond coverage');
    deliver();
    sample('near eof');
    editTick = 21;
    view.dispatch({changes: {from: 0, to: 1, insert: '\t'}});
    editTick = 0;
    sample('edit before detach');
    armIdle();
    view.dispatch({effects: slot.reconfigure([])});
    sample('detach');
    for (const tail of [1000, 1001]) {
        view.destroy();
        filters = extenders = 0;
        const length = mountEnd + tail;
        const count = Math.floor((length - 7) / (line.length + 1));
        const fill = length - 7 - count * (line.length + 1);
        view = editor(Text.of(['[', ...Array(count).fill(line), ' '.repeat(fill) + 'null]']));
        await scroll(0);
        check(view.state.doc.length - view.viewport.to === tail, `exact ${tail}-unit tail`);
        sample(`tail ${tail} mount`);
        deliver();
        sample(`tail ${tail} first`);
        if (tail === 1001) {
            deliver();
            sample(`tail ${tail} ahead`);
        }
    }
    globalThis.nativeSupport = captures.map(row => JSON.stringify(row));
} finally {
    view.destroy();
    navigator.scheduling.isInputPending = pending;
    ParseContext.prototype.work = work;
    Date.now = now;
    [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback] = timers;
}
