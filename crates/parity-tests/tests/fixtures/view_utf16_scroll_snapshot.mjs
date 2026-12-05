// From the repository root (use the local SHA-512-pinned archives):
// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs /tmp/java-assigned-pins.10yGCH "$CHROME" @codemirror/view crates/parity-tests/tests/fixtures/view_utf16_scroll_snapshot.mjs
// View 6.44.0, State 6.7.6. Observe requests and raw scroller writes, not layout parity.
import {EditorSelection, EditorState, StateEffect} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const lines = Array.from({length: 20}, (_, i) => `line ${i} 😀 end`);
lines[7] += '\ud83d';
lines[8] = '\ude00' + lines[8];
const doc = lines.join('\n'), shortDoc = 'A😀';
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const block = ({from, top}) => ({from, top});
const extensions = [EditorView.cursorScrollMargin.of({x: 7, y: 11}), EditorView.theme({
    '&': {width: '100px', height: '84px'},
    '.cm-scroller': {overflow: 'auto'},
    '.cm-content': {paddingTop: '6px', font: '16px/20px monospace'},
})];
const state = doc => EditorState.create({doc, extensions});
function mount(config = {}) {
    return new EditorView({state: state(doc), parent: document.body, ...config});
}

function capture() {
    const view = mount();
    try {
        view.measure();
        const layout = view.viewState;
        const line = view.state.doc.line(9);
        view.scrollDOM.scrollTop = layout.lineBlockAt(line.from).top + 5;
        view.scrollDOM.scrollLeft = 17;
        view.measure();
        const geometry = {
            offset: {x: view.scrollDOM.scrollLeft, y: view.scrollDOM.scrollTop},
            paddingTop: layout.paddingTop,
            viewportFrom: layout.viewport.from,
            firstViewportBlock: block(layout.viewportLines[0]),
        };
        let probe;
        const lookup = layout.lineBlockAtHeight;
        layout.lineBlockAtHeight = function(height) {
            const result = lookup.call(this, height);
            probe = {height, block: block(result)};
            return result;
        };
        const effect = view.scrollSnapshot();
        const anchor = effect.value.range.head;
        if (anchor !== line.from || !geometry.offset.x || !geometry.offset.y)
            throw Error('capture must anchor at the low surrogate of line 9 with nonzero offsets');
        return {effect, anchor, geometry, probe};
    } finally {
        view.destroy();
    }
}

const {effect, anchor, geometry, probe} = capture();
const join = [anchor - 1, anchor, []]; // Delete LF between the two surrogate halves.
const insert = [anchor - 1, anchor - 1, [0xd800, 88]];
const prepend = [0, 0, [0xdc00, 89, 10]];
const reveal = EditorView.scrollIntoView(EditorSelection.range(7, 2), {x: 'center', y: 'end', xMargin: 2, yMargin: 8});
const toChange = ([from, to, insert]) => ({from, to, insert: String.fromCharCode(...insert)});
const mapped = effect.map(state(doc).changes(toChange(join)));
const interior = mapped.value.range.head, joined = doc.slice(0, anchor - 1) + doc.slice(anchor);
if (interior !== anchor - 1 || joined.charCodeAt(interior - 1) !== 0xd83d || joined.charCodeAt(interior) !== 0xde00)
    throw Error('the mapped anchor must be an exact surrogate interior');
const emptyMapped = effect.map(state(shortDoc).changes([]));
if (emptyMapped.value.range.head !== anchor) throw Error('empty mapping must preserve the anchor');
const effects = {restore: effect, reveal, mapped, emptyMapped,
    phrase: StateEffect.appendConfig.of(EditorState.phrases.of({test: 'changed'}))};

function spec(tr) {
    return {
        effects: (tr.effects ?? []).map(name => effects[name]),
        changes: tr.edit && toChange(tr.edit),
        scrollIntoView: !!tr.auto,
        selection: tr.auto ? EditorSelection.single(7, 2) : undefined,
    };
}

function run({name, batches = [], initial, reset}) {
    const view = initial ? mount({state: state(shortDoc), scrollTo: effect}) : mount();
    try {
        const targets = [];
        const scroll = view.scrollDOM;
        // setState replaces docView, so attach the observer after any reset.
        const observe = () => {
            const original = view.docView.scrollIntoView;
            view.docView.scrollIntoView = function(target) {
                const {range, x, y, xMargin, yMargin} = target;
                if (!target.isSnapshot) {
                    targets.push({reveal: [range.anchor, range.head, x, y, xMargin, yMargin, range.assoc]});
                    return original.call(this, target);
                }
                const top = view.viewState.lineBlockAt(range.head).top;
                const assigned = {};
                for (const [key, prop] of [['x', 'scrollLeft'], ['y', 'scrollTop']]) {
                    const {get, set} = Object.getOwnPropertyDescriptor(Element.prototype, prop);
                    Object.defineProperty(scroll, prop, {configurable: true,
                        get() { return get.call(this); },
                        set(value) { assigned[key] = value; set.call(this, value); },
                    });
                }
                try {
                    original.call(this, target);
                } finally {
                    delete scroll.scrollLeft;
                    delete scroll.scrollTop;
                }
                targets.push({restore: {anchor: range.head, top, assigned}});
            };
        };
        observe();
        for (const batch of batches) {
            const old = view.docView;
            let next = view.state;
            const transactions = batch.map(step => {
                const tr = next.update(spec(step));
                next = tr.state;
                return tr;
            });
            view.update(transactions);
            if (old !== view.docView) observe();
        }
        if (reset) {
            view.setState(state(shortDoc));
            observe();
            if (reset === 'restore') view.dispatch({effects: emptyMapped});
        }
        view.measure();
        return {name, batches, initial, reset, targets};
    } finally {
        view.destroy();
    }
}

globalThis.nativeSupport = [
    {lines: lines.map(units), short: units(shortDoc), geometry, probe, anchor, join, interior},
    run({name: 'last restore overrides reveal and automatic caret', batches: [[{auto: true, effects: ['reveal', 'restore']}]]}),
    run({name: 'last reveal overrides restore and automatic caret', batches: [[{auto: true, effects: ['restore', 'reveal']}]]}),
    run({name: 'later automatic caret overrides restore', batches: [[{effects: ['restore']}, {auto: true}]]}),
    run({name: 'restore maps to surrogate interior in accepted batch and stays before insertion',
        batches: [[{effects: ['restore']}, {edit: join}, {edit: insert}]]}),
    run({name: 'pending restore maps across two accepted updates',
        batches: [[{effects: ['restore']}], [{edit: join}, {edit: prepend}]]}),
    run({name: 'explicitly mapped effect in result coordinates', batches: [[{edit: join, effects: ['mapped']}]]}),
    run({name: 'restore clips to batch starting length before later insertion mapping',
        batches: [[{edit: [0, doc.length, []]}], [{edit: prepend, effects: ['restore']}, {edit: prepend}]]}),
    run({name: 'phrase reset drops pending and same-batch scroll requests',
        batches: [[{effects: ['restore']}], [{effects: ['reveal', 'restore', 'phrase']}]]}),
    run({name: 'direct reset clears pending restore', batches: [[{effects: ['restore']}]], reset: 'clear'}),
    run({name: 'reapply after reset clips preserved empty mapping', batches: [[{effects: ['restore']}]], reset: 'restore'}),
    run({name: 'initial restore clips to short document', initial: true}),
].map(row => JSON.stringify(row));
