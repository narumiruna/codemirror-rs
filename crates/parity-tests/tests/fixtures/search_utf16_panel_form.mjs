// Capture with capture_browser_fixture.mjs and @codemirror/search (6.7.3).
import {Compartment, EditorState, Text, Transaction} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {SearchQuery, closeSearchPanel, getSearchQuery, openSearchPanel, search, setSearchQuery} from '@codemirror/search';

const units = text => Array.from({length: text.length}, (_, at) => text.charCodeAt(at));
const string = codeUnits => String.fromCharCode(...codeUnits);
const parent = document.body.appendChild(document.createElement('div'));
const lines = ['cat Cat cat cat', 'tail cat 😀'].map(units);
const selection = [0, 3];
const config = {literal: true, caseSensitive: true};
const readOnly = new Compartment();
const transactions = [];
const view = new EditorView({parent, state: EditorState.create({
    doc: Text.of(lines.map(string)), selection: {anchor: selection[0], head: selection[1]},
    extensions: [search(config), readOnly.of(EditorState.readOnly.of(false)), EditorView.updateListener.of(update => {
        for (const tr of update.transactions) transactions.push({
            event: tr.annotation(Transaction.userEvent) ?? null, effects: tr.effects.length,
        });
    })],
})});
const rows = [JSON.stringify({lines, selection, config})];
const controls = () => Object.fromEntries(['search', 'replace', 'case', 're', 'word'].map(name =>
    [name, view.dom.querySelector(`.cm-search input[name=${name}]`)]));
const describe = query => ({
    search: units(query.search), replace: units(query.replace), caseSensitive: query.caseSensitive,
    regexp: query.regexp, wholeWord: query.wholeWord, literal: query.literal, test: !!query.test, valid: query.valid,
});
const querySpec = ({search, replace = [], test, ...options}) => new SearchQuery({
    ...options, search: string(search), replace: string(replace),
    test: test ? (_, state, from) => state.doc.lineAt(from).number >= 2 : undefined,
});
const cat = {search: units('cat'), caseSensitive: true, literal: true};
const edit = (field, text, event = 'change') => ({op: 'field', field, value: units(text), event});
const check = (field, value) => ({op: 'field', field, value, event: 'change'});
const enter = (field, shift = false) => ({op: 'enter', field, shift});
const set = (...queries) => ({op: 'set', queries});
try {
    for (const action of [
        {op: 'open'},
        edit('search', 'cat'), // The literal flag alone does not cause a commit.
        edit('search', '\ud800', 'input'), // Enter uses the query before keyup commits this draft.
        set({...cat, literal: false}), // Equality ignores literal, so keep the draft.
        enter('search', true),
        {op: 'field', field: 'search', event: 'keyup'},
        enter('search'), // No match, but still consumed.
        set({...cat, test: true}),
        {op: 'field', field: 'search', event: 'keyup'}, // Same fields, but drops the custom test.
        check('case', false),
        check('word', true),
        edit('search', 'c(a)t'),
        check('re', true),
        edit('replace', '[$1]\\n\udfff'),
        enter('search'),
        enter('replace', true),
        edit('search', '('), // Invalid input remains visible and stored.
        enter('search'),
        enter('replace'), // Refocus Find and seed from the current match.
        set({...cat, replace: units('next')}),
        edit('search', 'uncommitted', 'input'),
        set({search: units('changed')}, {...cat, replace: units('next'), literal: false}),
        {op: 'readonly', value: true},
        enter('replace'), // The retained panel has its old controls, but cannot edit.
        {op: 'close'},
        {op: 'open'}, // The new panel hides replacement controls.
        enter('replace'),
        set({search: units('Cat'), replace: units('hidden')}),
        edit('search', 'cat'), // A Find edit still carries the hidden replacement value.
        {op: 'readonly', value: false}, // Still hidden until reopen.
        {op: 'close'},
        {op: 'open'},
    ]) {
        let prevented = null;
        switch (action.op) {
            case 'open': openSearchPanel(view); break;
            case 'close': closeSearchPanel(view); break;
            case 'readonly': view.dispatch({effects: readOnly.reconfigure(EditorState.readOnly.of(action.value))}); break;
            case 'set': view.dispatch({effects: action.queries.map(query => setSearchQuery.of(querySpec(query)))}); break;
            case 'field': {
                const field = controls()[action.field];
                if (Array.isArray(action.value)) field.value = string(action.value);
                else if (action.value != null) field.checked = action.value;
                field.dispatchEvent(new Event(action.event, {bubbles: true}));
                break;
            }
            case 'enter': {
                const field = controls()[action.field];
                if (!field) {
                    prevented = false;
                    break;
                }
                field.focus();
                const event = new KeyboardEvent('keydown', {
                    key: 'Enter', keyCode: 13, shiftKey: action.shift, bubbles: true, cancelable: true,
                });
                field.dispatchEvent(event);
                prevented = event.defaultPrevented;
                break;
            }
        }
        const fields = controls();
        const form = fields.search ? {
            search: units(fields.search.value), replace: fields.replace ? units(fields.replace.value) : null,
            caseSensitive: fields.case.checked, regexp: fields.re.checked, wholeWord: fields.word.checked,
        } : null;
        const {anchor, head} = view.state.selection.main;
        rows.push(JSON.stringify({action, prevented, form, query: describe(getSearchQuery(view.state)),
            doc: view.state.doc.toJSON().map(units), selection: [anchor, head], transactions: transactions.splice(0)}));
    }
} finally {
    view.destroy();
    parent.remove();
}
globalThis.nativeSupport = rows;
