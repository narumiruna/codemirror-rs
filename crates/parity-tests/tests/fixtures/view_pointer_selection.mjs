// Capture with capture_browser_fixture.mjs and @codemirror/view.
import {EditorSelection, EditorState, Prec, RangeSet} from '@codemirror/state';
import {Decoration, EditorView, rectangularSelection} from '@codemirror/view';

const rows = [], encoder = new TextEncoder();
const width = str => encoder.encode(str).length;
function scenario(name, source, config, run) {
    let raw = source, hit, fired = false;
    const steps = [];
    const units = () => raw.replace(/\r\n?/g, '\n');
    function byte(at) {
        let units = 0, bytes = 0;
        for (const [part] of raw.matchAll(/\r\n|[^]/gu)) {
            if (units === at) return bytes;
            units += part === '\r\n' ? 1 : part.length;
            bytes += width(part);
        }
        if (units === at) return bytes;
        throw Error(`No UTF-8 endpoint at ${at} in ${raw}`);
    }
    const initial = config.selection || [[0, 0]];
    const extensions = [
        EditorState.allowMultipleSelections.of(config.multiple ?? true),
        EditorView.updateListener.of(update => {
            if (update.transactions.some(tr => tr.isUserEvent('select.pointer'))) fired = true;
        }),
    ];
    if (config.wordChars) extensions.push(EditorState.languageData.of(() => [{wordChars: config.wordChars}]));
    if (config.rectangle) extensions.push(rectangularSelection());
    if (config.policy) extensions.push(
        Prec.high(EditorView.clickAddsSelectionRange.of(event => event.altKey)),
        EditorView.clickAddsSelectionRange.of(() => true),
    );
    if (config.atoms) extensions.push(EditorView.atomicRanges.of(() => RangeSet.of(
        config.atoms.map(([from, to]) => Decoration.mark({class: 'atom'}).range(from, to)), true,
    )));
    const view = new EditorView({state: EditorState.create({doc: raw,
        selection: EditorSelection.create(initial.map(([a, h]) => EditorSelection.range(a, h)), config.main ?? 0),
        extensions,
    }), parent: document.body});
    const fixture = {
        name, source, wordChars: config.wordChars, multiple: config.multiple, policy: config.policy,
        rectangle: config.rectangle,
        atoms: (config.atoms ?? []).map(([f, t]) => [byte(f), byte(t)]),
        initial: initial.map(([a, h]) => [byte(a), byte(h)]), main: config.main ?? 0, steps,
    };
    view.posAndSideAtCoords = () => hit;
    if (config.rectangle) view.posAtCoords = () => hit.pos;
    view.focus();
    function at(text, offset = 0) {
        const from = units().indexOf(text);
        if (from < 0) throw Error(`Need ${text} in ${name}`);
        return from + offset;
    }
    function record(action) {
        const {selection} = view.state;
        steps.push({action, doc: raw, fired, main: selection.mainIndex,
            selection: selection.ranges.map(r => [byte(r.anchor), byte(r.head), r.assoc, r.undirectional]),
        });
    }
    function pointer(type, pos, assoc, detail = 1, options = {}) {
        hit = {pos, assoc};
        fired = false;
        const target = type === 'mousedown' ? view.contentDOM : view.dom.ownerDocument;
        // Stay outside the native DOM selection rectangles. The scripted hit
        // then exercises the selection gesture, not browser text dragging.
        target.dispatchEvent(new MouseEvent(type, {button: 0, buttons: type === 'mouseup' ? 0 : 1,
            bubbles: true, cancelable: true, detail, clientX: -50, clientY: -50,
            ctrlKey: !!options.control, altKey: !!options.alt, shiftKey: !!options.shift}));
        if (type !== 'mouseup') record({type, at: byte(pos), assoc, detail, options});
    }
    function down(pos, assoc, detail = 1, options) { pointer('mousedown', pos, assoc, detail, options); }
    function move(pos, assoc) { pointer('mousemove', pos, assoc); }
    function up() { if (hit) pointer('mouseup', hit.pos, hit.assoc); }
    function edit(from, to, insert) {
        fired = false;
        const change = [byte(from), byte(to), insert];
        const bytes = encoder.encode(raw);
        const decoder = new TextDecoder();
        raw = decoder.decode(bytes.subarray(0, change[0])) + insert + decoder.decode(bytes.subarray(change[1]));
        view.dispatch({changes: {from, to, insert}});
        if (view.state.doc.toString() !== units()) throw Error(`Projection mismatch in ${name}`);
        record({type: 'edit', change});
    }
    function click(...args) { down(...args); up(); }
    try {
        run({at, down, move, up, click, edit});
        rows.push(JSON.stringify(fixture));
    } finally {
        view.destroy();
    }
}

scenario('groups, edges, mixed line breaks', 'élan--go  \t👩‍💻\r\n\r終$末\nx', {wordChars: '$'}, ({at, click, down, move, up}) => {
    click(at('--'), -1, 2);
    click(at('--'), 1, 2);
    click(at('  '), 1, 2);
    click(at('👩'), 1, 2);
    click(at('\n\n', 1), -1, 2);
    click(at('$'), 1, 2);
    click(at('終'), -1, 3);
    click(at('\n\n', 1), -1, 3);
    click(at('lan'), 1, 3);
    down(at('👩'), 1, 2);
    move(at('--'), 1);
    up();
});
scenario('add, remove and extend baseline ranges', 'alpha βeta gamma', {selection: [[0, 2], [7, 7]], main: 1}, ({at, click, down, move, up}) => {
    click(at('alpha', 2), -1, 1, {control: true});
    click(at('gamma'), 1, 1, {control: true});
    click(at('βeta', 2), 1, 2, {control: true, shift: true});
    down(at('gamma'), 1, 1, {shift: true});
    move(at('alpha', 1), 1);
    up();
});
scenario('add policy precedence, cursor association, mapped start', 'abc 🧪 def', {policy: true}, ({at, click, down, move, up, edit}) => {
    click(at('abc', 1), -1, 1, {control: true});
    click(at('abc', 1), 1);
    click(at('abc', 1), 1);
    click(at('def', 2), -1, 1, {alt: true});
    down(at('def'), -1, 1);
    edit(at('def'), at('def'), '舟');
    move(at('abc', 2), 1);
    up();
});
scenario('disabled multiple selections ignore add policy', 'abc def', {multiple: false, policy: true}, ({at, click}) => {
    click(at('def'), 1, 1, {alt: true});
});
scenario('atomic ties use UTF-16 and directed endpoints expand', '💻a test value end', {atoms: [[0, 5], [4, 12]]}, ({at, click, down, move, up}) => {
    click(at('a'), 1);
    click(at('test'), 1);
    click(at('test', 2), 1, 2);
    down(at('end'), 1);
    move(at('test', 1), 1);
    up();
});

scenario('rectangle columns count Hangul Jamo and tab extenders', 'a가Z\r\nabcW\r\na\t́Z', {rectangle: true},
    ({at, down, move, up}) => {
        down(at('ᅡ'), 1, 1, {alt: true});
        move(at('W'), 1);
        move(at('a\t', 1), 1);
        up();
        down(at('a\t', 2), 1, 1, {alt: true});
        move(at('W'), 1);
        up();
    });

globalThis.nativeSupport = rows;
