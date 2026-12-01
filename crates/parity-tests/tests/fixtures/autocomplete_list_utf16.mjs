// Capture with capture_browser_fixture.mjs and @codemirror/autocomplete.
import {autocompletion, completeFromList, CompletionContext, completionStatus, startCompletion} from '@codemirror/autocomplete';
import {EditorState} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const encoder = new TextEncoder();
const byteAt = (state, pos) => encoder.encode(state.sliceDoc(0, pos)).length;
const rows = [];
for (const [name, prefix, labels] of [
    ['leading class uses the first UTF-16 unit', 'é 😃', ['😀tail', '!😃tag']],
    ['tail joins UTF-16 units from different labels', 'é a🐀', ['a😀', '!𐐀']],
    ['tail rejects an absent low surrogate', 'é a😄', ['a😀', '!𐐀']],
    ['tail rejects an absent high surrogate', 'é a🀀', ['a😀', '!𐐀']],
    ['match starts after a character outside the classes', 'é a😄a🐀', ['a😀', '!𐐀']],
    ['tail units cannot start a match', 'é 🐀', ['a😀', '!𐐀']],
    ['ordinary supplementary prefix', 'é !😀', ['!😀note']],
    ['ASCII word list', 'é xy', ['alpha', 'axis']],
    ['BMP symbolic list', 'é §文', ['§文note']],
]) {
    const doc = prefix + ' rest';
    const pos = prefix.length;
    const state = EditorState.create({doc, selection: {anchor: pos}});
    const source = completeFromList(labels);
    const from = [false, true].map(explicit => {
        const result = source(new CompletionContext(state, pos, explicit));
        return result ? byteAt(state, result.from) : null;
    });
    rows.push({name, doc, at: byteAt(state, pos), labels, from});
}

// Observe whether typing drops the now-unmatched result or schedules a new query.
const labels = ['a😀', '!𐐀'];
for (const insert of ['🐀', '😄', '😀']) {
    const view = new EditorView({state: EditorState.create({doc: 'a', selection: {anchor: 1},
        extensions: autocompletion({override: [completeFromList(labels)]})})});
    try {
        startCompletion(view);
        for (let i = 0; i < 30 && completionStatus(view.state) === 'pending'; i++) {
            await new Promise(resolve => setTimeout(resolve, 10));
        }
        const before = completionStatus(view.state);
        if (before !== 'active') throw new Error('Initial completion did not open');
        view.dispatch(view.state.replaceSelection(insert), {userEvent: 'input.type'});
        rows.push({insert, labels, before, after: completionStatus(view.state)});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
