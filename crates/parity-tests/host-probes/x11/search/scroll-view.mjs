import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {findNext, search, SearchQuery, setSearchQuery} from '@codemirror/search';

const output = [];
let caller = null;
let state = EditorState.create({doc: 'one one', extensions: search({scrollToMatch(range, view) {
    if (view.state !== state || caller) throw Error('expected one callback from the shared start');
    caller = view;
    return EditorView.scrollIntoView(range, {y: view.hasFocus ? 'center' : 'nearest'});
}})});
state = state.update({effects: setSearchQuery.of(new SearchQuery({search: 'one'}))}).state;
const views = [0, 1].map(() => new EditorView({state, parent: document.body,
    dispatchTransactions(trs, view) {
        view.update(trs);
        for (const tr of trs) if (tr.isUserEvent('select.search')) {
            if (caller !== view || tr.startState !== state) throw Error('wrong caller');
            caller = null;
            const [announcement, scroll] = tr.effects;
            if (!announcement.is(EditorView.announce) || !scroll.is(EditorView.scrollIntoView(0).type))
                throw Error('expected announcement then reveal');
            const {range, y} = scroll.value;
            output.push(JSON.stringify([range.from, range.to, view.hasFocus, y]));
        }
    },
}));
for (const owner of views) {
    for (const view of views) view.setState(state);
    owner.focus();
    for (const view of views) if (!findNext(view)) throw Error('expected match');
}
for (const view of views) view.destroy();
globalThis.nativeSupport = output;
