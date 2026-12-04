// From the repository root, after checking the pinned archives exist offline:
// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archive-root> <chrome-executable> @codemirror/lang-lezer crates/languages/tests/fixtures/lezer_unit_schedule.mjs crates/parity-tests/tests/fixtures/capture_static_browser_driver.mjs
// @codemirror/language 6.13.1, @codemirror/view 6.44.0, @codemirror/lang-lezer 6.0.2.
import {lezer} from '@codemirror/lang-lezer';
import {Language, ParseContext, syntaxParserRunning, syntaxTree} from '@codemirror/language';
import {Compartment, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const check = (condition, message) => { if (!condition) throw Error(message); };
const slot = new Compartment();
const line = `// \ud800😀\r${'x'.repeat(86)}`;
const lines = ['@top Main { Item* }', ...Array(2800).fill(line), "Item { 'x' }"];
const doc = Text.of(lines);
const captures = [];
const queued = new Map();
const deadlines = new Map();
const calls = [];
const now = Date.now;
const timers = [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback];
const work = ParseContext.prototype.work;
let id = 1_000_000_000, clock = 0, editTick = 0, interrupt = false;
Date.now = () => (clock += editTick);
// Deliver only the stock worker's 100ms timer and requestIdleCallback by hand.
// Layout, scrolling, state updates, and all parse work are real.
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

const view = new EditorView({doc, parent: document.body, extensions: [slot.of(lezer()), EditorView.theme({
    '&': {height: '120px'},
    '.cm-scroller': {overflow: 'auto', lineHeight: '20px'},
})]});
const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
async function scroll(top) {
    view.scrollDOM.scrollTop = top;
    view.scrollDOM.dispatchEvent(new Event('scroll'));
    await frame();
    await frame();
}
function sample(step, extra = {}) {
    const context = view.state.field(Language.state, false)?.context;
    check(queued.size <= 1 && deadlines.size === 0, 'only one wake can be pending');
    check(syntaxParserRunning(view) === (queued.size !== 0), 'working flag');
    captures.push({step, viewport: [view.viewport.from, view.viewport.to], len: view.state.doc.length,
        covered: context?.treeLen ?? null, treeEnd: syntaxTree(view.state).length,
        pending: queued.size === 1, work: calls.splice(0), ...extra});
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
    await scroll(5000);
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
    // An accepted edit maps the viewport and invalidates the prior tree.
    // Limit only the synchronous Apply parse to expose the worker decision.
    const insert = '// \ud801\r\n';
    editTick = 21;
    view.dispatch({changes: {from: 0, insert: Text.of([insert.slice(0, -1), ''])}});
    editTick = 0;
    sample('accepted edit', {insert: Array.from({length: insert.length}, (_, i) => insert.charCodeAt(i))});
    deliver();
    sample('edited visible');
    deliver();
    sample('edited ahead');
    await scroll(55000);
    sample('scroll beyond coverage');
    deliver();
    sample('near eof');
    editTick = 21;
    view.dispatch({changes: {from: 3, to: 4, insert: 'a'}});
    editTick = 0;
    sample('edit before detach');
    armIdle();
    view.dispatch({effects: slot.reconfigure([])});
    sample('detach');
    globalThis.nativeSupport = captures.map(row => JSON.stringify(row));
} finally {
    view.destroy();
    navigator.scheduling.isInputPending = pending;
    ParseContext.prototype.work = work;
    Date.now = now;
    [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback] = timers;
}
