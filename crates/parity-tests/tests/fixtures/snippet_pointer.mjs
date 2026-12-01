// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {EditorView} from '@codemirror/view';
import {EditorState, Prec} from '@codemirror/state';
import {hasNextSnippetField, hasPrevSnippetField, nextSnippetField, snippet} from '@codemirror/autocomplete';

const rows = [];
const utf8 = new TextEncoder();
function scenario(name, source, template, run) {
    const steps = [];
    let fallback, update;
    const view = new EditorView({doc: source, parent: document.body, extensions: [
        EditorState.allowMultipleSelections.of(true),
        EditorView.updateListener.of(value => { update = value.transactions[0]; }),
        // Stop the regular pointer selection so we only measure the snippet handler.
        Prec.lowest(EditorView.domEventHandlers({mousedown() { fallback = true; return true; }})),
    ]});
    const text = () => view.state.doc.toString();
    const byte = pos => utf8.encode(text().slice(0, pos)).length;
    const at = (part, offset = 0) => {
        const found = text().indexOf(part);
        if (found < 0) throw Error(`Missing ${part} in ${text()}`);
        return found + offset;
    };
    function record(action, handled) {
        steps.push({action, handled, doc: text(),
            selection: view.state.selection.ranges.map(r => [byte(r.anchor), byte(r.head)]),
            hasNext: hasNextSnippetField(view.state), hasPrev: hasPrevSnippetField(view.state),
            scroll: update?.scrollIntoView ?? false});
    }
    function click(pos) {
        fallback = false;
        update = undefined;
        // Supply the result of host hit testing, including offsets shared by two fields.
        view.posAtCoords = () => pos;
        view.contentDOM.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true}));
        record({click: pos == null ? null : byte(pos)}, !fallback);
    }
    function insert() {
        update = undefined;
        const pos = view.state.doc.length;
        snippet(template)(view, null, pos, pos);
        record({insert: true}, true);
    }
    function edit(from, to, insert) {
        update = undefined;
        const action = {edit: [byte(from), byte(to), insert]};
        view.dispatch({changes: {from, to, insert}});
        record(action, true);
    }
    function next() {
        update = undefined;
        record({next: true}, nextSnippetField(view));
    }
    try {
        run({at, click, edit, insert, next});
        rows.push({name, source, template, steps});
    } finally {
        view.destroy();
    }
}

scenario('linked-and-final', '🧪 pre ', '(${1:é}) ${2:文} / ${2:β} # ${0}', ({at, click, insert}) => {
    click(0);
    insert();
    click(at('é'));
    click(at('β', 1)); // Inclusive end of the second occurrence.
    click(null);
    click(at('pre'));
    click(at('é'));
    click(at('# ', 2)); // Final empty stop clears the session.
    click(at('β'));
});
scenario('mapped-and-keyboard', '', '(${1:one}) [${2:é}] / ${2:文} ; ${3:end}${0}', ({at, click, edit, insert, next}) => {
    insert();
    edit(0, 0, '🧪');
    edit(at('文'), at('文', 1), 'λ🙂');
    next();
    next();
    click(at('λ🙂', 3));
    next();
});
scenario('shared-boundaries', '', '${2:β}${1:é}${2:γ}::${3:x}${0}', ({at, click, insert}) => {
    insert();
    click(at('é')); // The earlier template site is field 2, not field 1.
    click(at('γ')); // The earlier template site is now field 1.
});
scenario('coincident-empty-fields', '', '${2}${1} / ${2} / ${3:z}${0}', ({click, insert}) => {
    insert();
    click(0);
    click(0); // The first match is already active. Do not search for another.
});

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
