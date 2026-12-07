// Run with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {bracketMatching} from '@codemirror/language';
import {Compartment} from '@codemirror/state';
import {oneDark} from '@codemirror/theme-one-dark';
import {Decoration, EditorView} from '@codemirror/view';

// A language can supply these marks without installing bracketMatching's CSS.
const marks = EditorView.decorations.of(Decoration.set(['matching', 'nonmatching'].map((kind, i) =>
    Decoration.mark({class: `cm-${kind}Bracket`}).range(i, i + 1))));
const host = (matching, nonmatching) => EditorView.theme({
    '.cm-matchingBracket': {backgroundColor: matching},
    '.cm-nonmatchingBracket': {backgroundColor: nonmatching},
});
const a = host('#123456', '#abcdef'), b = host('#2468ac', 'transparent'), slot = new Compartment();
const view = new EditorView({doc: '()', parent: document.body, extensions: [marks, slot.of([])]});
const rows = [];
function sample(label) {
    const fills = [];
    for (const focus of [false, true]) {
        if (focus) view.focus(); else view.contentDOM.blur();
        view.update([]);
        if (view.hasFocus !== focus) throw Error('unexpected focus');
        for (const kind of ['matching', 'nonmatching']) {
            const css = getComputedStyle(view.contentDOM.querySelector(`.cm-${kind}Bracket`)).backgroundColor;
            const [r, g, b, alpha = 1] = css.match(/[\d.]+/g).map(Number);
            fills.push([r, g, b, Math.round(alpha * 255)].map(v => v.toString(16).padStart(2,'0')).join(''));
        }
    }
    rows.push([label, ...fills].join('\t'));
}
sample('bare');
view.dispatch({effects: slot.reconfigure([a, b, oneDark])});
sample('theme');
view.dispatch({effects: slot.reconfigure([a, b])});
sample('removed');
const peer = new EditorView({parent: document.body, extensions: [b, a]});
sample('reordered');
peer.destroy();
sample('closed');
const stock = new EditorView({parent: document.body, extensions: [bracketMatching()]});
sample('stock');
stock.destroy();
view.destroy();
globalThis.nativeSupport = rows;
