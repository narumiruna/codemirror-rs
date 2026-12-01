// Capture with capture_browser_fixture.mjs, @codemirror/search,@codemirror/theme-one-dark,
// and one_dark_controls_driver.mjs. The driver presses the real Find button.
import {Compartment, EditorSelection, Prec} from '@codemirror/state';
import {openSearchPanel, search} from '@codemirror/search';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {syntaxHighlighting} from '@codemirror/language';
import {EditorView, activateHover, closeHoverTooltip, highlightSpecialChars, hoverTooltip} from '@codemirror/view';

const rgbaPattern = /rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)/g;
function rgba([, r, g, b, a = 1]) {
    return [Number(r), Number(g), Number(b), Math.round(255 * Number(a))]
        .map(byte => byte.toString(16).padStart(2, '0')).join('');
}
function color(css) {
    const [match] = css.matchAll(rgbaPattern);
    if (match?.[0] !== css) throw new Error(`unexpected color: ${css}`);
    return rgba(match);
}
function edge(style, side) {
    const width = Number.parseFloat(style[`border${side}Width`]);
    return width ? [width, color(style[`border${side}Color`]), style[`border${side}Style`]] : null;
}
function tooltip(label) {
    return hoverTooltip(() => ({pos: 0, end: 6, arrow: true, create() {
        const dom = document.createElement('div');
        dom.textContent = label;
        return {dom};
    }}));
}

const dark = EditorView.theme({}, {dark: true});
const highlight = syntaxHighlighting(oneDarkHighlightStyle);
const panel = Prec.high(EditorView.theme({'.cm-panels': {color: '#8e401c'}}));
const inner = EditorView.theme({'.cm-search': {color: '#ab6824'}});
const theme = new Compartment();
const doc = 'needle\u200b\nneedle';
const selection = EditorSelection.single(0, 6);
const first = tooltip('first'), second = tooltip('second'), third = tooltip('third');
const view = new EditorView({doc, selection, parent: document.body, extensions: [
    search({top: true}), highlightSpecialChars(), first, second, third, theme.of([]),
]});
if (!openSearchPanel(view)) throw new Error('Search did not open');
const button = view.dom.querySelector('button.cm-button[name=next]');
if (!button) throw new Error('missing Find Next button');
activateHover(view, 1, 1);
view.measure();
const host = view.dom.querySelector('.cm-tooltip-hover');
if (!host?.querySelector('.cm-tooltip-arrow')) throw new Error('missing hover host or arrow');
const rows = [];
const steps = [
    ['light', []],
    ['highlight-only', highlight],
    ['dark', dark],
    ['one-dark', oneDarkTheme],
    ['combined', [oneDark, panel]],
    ['immediate-parent', [oneDark, panel, inner]],
    ['theme-removed', dark],
    ['first-section-removed', [], 'remove'],
    ['all-restored', [], 'restore'],
];

function check() {
    if (!button.isConnected || !host.isConnected || view.state.doc.toString() !== doc ||
        !view.state.selection.eq(selection)) throw new Error('replaced controls or changed editor state');
}

globalThis.controls = {
    steps: steps.length,
    prepare(index) {
        const [name, extensions, sectionAction] = steps[index];
        view.dispatch({effects: theme.reconfigure(extensions)});
        if (sectionAction === 'remove') view.dispatch({effects: closeHoverTooltip(first)});
        else if (sectionAction === 'restore') activateHover(view, 1, 1, {tooltip: first});
        view.measure();
        check();
        const sections = [...host.querySelectorAll(':scope > .cm-tooltip-section')];
        const labels = sections.map(node => node.textContent);
        if (sections[0] !== host.firstElementChild ||
            labels.join(',') !== (sectionAction === 'remove' ? 'second,third' : 'first,second,third')) {
            throw new Error(`unexpected hover sections: ${labels}`);
        }
        const special = view.contentDOM.querySelector('.cm-specialChar');
        if (!special) throw new Error('missing special character glyph');
        rows.push({name, dark: view.state.facet(EditorView.darkTheme),
            parent: color(getComputedStyle(button.parentElement).color),
            sections: sections.map(node => [node.textContent, edge(getComputedStyle(node), 'Top')]),
            special: [special.textContent, color(getComputedStyle(special).color)],
            button: []});
        const rect = button.getBoundingClientRect();
        const point = {x: rect.x + rect.width / 2, y: rect.y + rect.height / 2};
        if (document.elementFromPoint(point.x, point.y) !== button) throw new Error('button is obscured');
        return point;
    },
    button(pressed) {
        check();
        if (button.matches(':active') !== pressed) throw new Error(`unexpected button active state: ${pressed}`);
        const style = getComputedStyle(button);
        const gradient = [...style.backgroundImage.matchAll(rgbaPattern)];
        if (gradient.length !== 2 || style.backgroundImage !== `linear-gradient(${gradient[0][0]}, ${gradient[1][0]})`) {
            throw new Error(`expected a two-stop top-to-bottom gradient: ${style.backgroundImage}`);
        }
        rows.at(-1).button.push({text: color(style.color), gradient: gradient.map(rgba),
            edges: ['Top', 'Right', 'Bottom', 'Left'].map(side => edge(style, side)),
            radii: ['TopLeft', 'TopRight', 'BottomRight', 'BottomLeft']
                .map(corner => Number.parseFloat(style[`border${corner}Radius`]))});
    },
    finish() {
        check();
        view.destroy();
        globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
        finishCapture();
    },
};
let finishCapture;
await new Promise(resolve => { finishCapture = resolve; });
