// Replay with capture_browser_fixture.mjs, @codemirror/theme-one-dark,@codemirror/lint,
// and capture_static_browser_driver.mjs. Read the outer hover body, not the severity stripe.
import {linter, setDiagnostics} from '@codemirror/lint';
import {syntaxHighlighting} from '@codemirror/language';
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, activateHover} from '@codemirror/view';

const doc = 'abc';
const slot = new Compartment();
const lint = linter(null);
const top = Prec.lowest(EditorView.theme({'.cm-tooltip': {borderTopColor: '#8b542e'}}));
const right = EditorView.theme({'.cm-tooltip': {borderRightColor: 'rgba(16, 64, 128, 0.5)'}});
const dark = EditorView.theme({}, {dark: true});
const open = (root, extensions) => {
    const view = new EditorView({root, parent: root.body, doc, extensions: [...extensions, slot.of([])]});
    view.dispatch(setDiagnostics(view.state, [{from: 0, to: 2, severity: 'warning', message: 'check'}]));
    activateHover(view, 1, 1);
    view.measure();
    return view;
};
function rgba(css) {
    const [r, g, b, a = 1] = css.match(/[\d.]+/g).map(Number);
    return [r, g, b, Math.round(a * 255)].map(value => value.toString(16).padStart(2, '0')).join('');
}
function paint(view) {
    const body = view.dom.querySelector('.cm-tooltip.cm-tooltip-hover');
    const diagnostic = body?.querySelector('.cm-tooltip-lint .cm-diagnostic-warning');
    if (diagnostic?.textContent !== 'check' || view.state.doc.toString() !== doc || view.state.selection.main.head !== 0) {
        throw Error('Missing hover or changed editor state');
    }
    const style = element => view.root.defaultView.getComputedStyle(element);
    if (style(diagnostic).borderLeft !== '5px solid rgb(255, 165, 0)') throw Error('Missing severity stripe');
    const css = style(body);
    return ['Top', 'Right', 'Bottom', 'Left'].map(side => {
        const width = parseFloat(css[`border${side}Width`]);
        const line = css[`border${side}Style`];
        return width || line !== 'none' ? [width, line, rgba(css[`border${side}Color`])] : null;
    });
}

const a = open(document, [top, lint, right]);
const state = a.state;
const rows = [{step: 'open', a: paint(a)}];
const b = open(document, [lint, top, right]);
rows.push({step: 'peer joins', a: paint(a), b: paint(b)});
b.destroy();
rows.push({step: 'peer closes', a: paint(a)});
if (a.state !== state) throw Error('Peer mount changed A’s state');

const iframe = document.body.appendChild(document.createElement('iframe'));
const c = open(iframe.contentDocument, [top, lint, right]);
const stock = open(document, [lint]);
rows.push({step: 'isolated and stock editors', a: paint(a), c: paint(c), stock: paint(stock)});
stock.destroy();
c.destroy();
iframe.remove();

for (const [step, extensions] of [
    ['dark appearance', dark],
    ['One Dark', oneDarkTheme],
    ['highlight only', syntaxHighlighting(oneDarkHighlightStyle)],
    ['removed', []],
]) {
    a.dispatch({effects: slot.reconfigure(extensions)});
    rows.push({step, a: paint(a)});
}
a.destroy();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
