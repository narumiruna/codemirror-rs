import {EditorState} from '@codemirror/state';
import {Decoration, EditorView, MatchDecorator, ViewUpdate} from '@codemirror/view';

const prefix = `😀${'x'.repeat(22)}`;
const doc = `${prefix}@cat tail @dog`;
const visibleFrom = prefix.length + 2;
const hidden = Decoration.replace({}).range(0, visibleFrom);
const view = new EditorView({
    state: EditorState.create({doc, extensions: EditorView.decorations.of(Decoration.set([hidden]))}),
    parent: document.body,
});
const matcher = new MatchDecorator({
    regexp: /@[a-z]+/g,
    decoration: Decoration.mark({class: 'match'}),
    maxLength: 2,
});
const encoder = new TextEncoder();
const interval = ({from, to}) => [from, to].map(pos => encoder.encode(doc.slice(0, pos)).length);
let matches = matcher.createDeco(view);
const rows = [];
function record(step, viewportMoved) {
    const ranges = [];
    for (let cursor = matches.iter(); cursor.value; cursor.next()) ranges.push(interval(cursor));
    rows.push(JSON.stringify({step, doc, viewport: interval(view.viewport),
        visible: view.visibleRanges.map(interval), viewportMoved, matches: ranges}));
}

try {
    record('seed with context across hidden edge', null);
    for (const [step, from] of [
        ['shrink interval only', visibleFrom],
        ['expand interval only', 0],
        ['move visible edge', visibleFrom + 3],
        ['restore visible edge in a narrow interval', visibleFrom],
        ['expand interval without rescanning context', 0],
    ]) {
        // Feed exact layout bounds to the pinned ViewState. Use its own
        // visible-range computation so neither flags nor pixel metrics are fixtures.
        const update = ViewUpdate.create(view, view.state, []);
        view.viewState.viewport = {from, to: view.state.doc.length};
        update.flags = view.viewState.computeVisibleRanges();
        matches = matcher.updateDeco(update, matches);
        record(step, update.viewportMoved);
    }
    globalThis.nativeSupport = rows;
} finally {
    view.destroy();
}
