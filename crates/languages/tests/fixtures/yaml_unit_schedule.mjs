// Offline replay: use the XML static Chromium driver with @codemirror/lang-yaml 6.1.3.
import {yaml} from '@codemirror/lang-yaml';
import {DocInput, Language, ParseContext, syntaxParserRunning, syntaxTree} from '@codemirror/language';
import {Compartment, Text} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {Tree} from '@lezer/common';

const check = (condition, message) => { if (!condition) throw Error(message); };
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const value = `["\ud800😀\r${'x'.repeat(76)}", keep]`;
const slot = new Compartment();
const captures = [], calls = [];
const queued = new Map(), deadlines = new Map();
const timers = [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback];
const now = Date.now;
const work = ParseContext.prototype.work;
const pending = navigator.scheduling?.isInputPending;
check(pending, 'Chromium must expose isInputPending');
let id = 1_000_000_000, clock = 0, editTick = 0, interrupt = false;
// Control delivery and the edit clock, not the stock parser or layout.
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
    if (typeof until === 'function') calls.push([target, Boolean(done)]);
    return done;
};

async function replay(name, doc) {
    const view = new EditorView({doc, parent: document.body, extensions: [slot.of(yaml()), EditorView.theme({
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
    const context = () => view.state.field(Language.state, false)?.context;
    function sample(step, extra = {}) {
        check(queued.size <= 1 && deadlines.size === 0, 'only one wake can be pending');
        check(syntaxParserRunning(view) === (queued.size !== 0), 'working flag');
        captures.push({name, step, viewport: [view.viewport.from, view.viewport.to],
            visible: view.visibleRanges.map(({from, to}) => [from, to]), len: view.state.doc.length,
            covered: context()?.treeLen ?? null, treeEnd: syntaxTree(view.state).length,
            pending: queued.size === 1, work: calls.splice(0), ...extra});
    }
    function* trees(tree) {
        yield tree;
        for (const child of tree.children) if (child instanceof Tree) yield* trees(child);
    }
    function stopped(cutoff) {
        const {parser, fragments} = context();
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
        const insert = '# added \ud801\r';
        editTick = 21;
        view.dispatch({changes: {from: 0, insert: Text.of([insert, ''])}});
        editTick = 0;
        sample('accepted edit', {insert: units(insert + '\n'), stop: stopped(context().treeLen)});
        const probe = stopped(view.viewport.to);
        deliver();
        sample('edited visible', {stop: probe});
        deliver();
        sample('edited ahead');
        await scroll(55000);
        sample('scroll beyond coverage');
        deliver();
        sample('near eof');
        editTick = 21;
        view.dispatch({changes: {from: 2, to: 3, insert: 'A'}});
        editTick = 0;
        sample('edit before detach');
        armIdle();
        view.dispatch({effects: slot.reconfigure([])});
        sample('detach');
    } finally {
        view.destroy();
    }
}

try {
    await replay('nested', Text.of(['root:', ...Array(2800).fill(`  - ${value}`), 'tail: old']));
    await replay('stream', Text.of([...Array(2800).fill(`--- ${value}`), '...']));
    globalThis.nativeSupport = captures.map(row => JSON.stringify(row));
} finally {
    navigator.scheduling.isInputPending = pending;
    ParseContext.prototype.work = work;
    Date.now = now;
    [window.setTimeout, window.clearTimeout, window.requestIdleCallback, window.cancelIdleCallback] = timers;
}
