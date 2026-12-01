// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
// Draw real selection, gutter, panel, and tooltip layers. Probe the cursor
// and completion selectors with inert elements to avoid input and timers.
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {codeFolding, foldEffect} from '@codemirror/language';
import {EditorView, drawSelection, highlightActiveLine, highlightActiveLineGutter, lineNumbers, showPanel, showTooltip} from '@codemirror/view';

const focused = '&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground';
const specs = {
    editor: ['&', ['', ''], ['color', 'backgroundColor']],
    content: ['.cm-content', ['.cm-content', ''], ['caretColor']],
    cursor: ['.cm-cursor', ['.fixture-cursor', ''], ['borderLeftColor']],
    dropCursor: ['.cm-dropCursor', ['.fixture-drop', ''], ['borderLeftColor']],
    selection: ['.cm-selectionBackground', ['.cm-selectionBackground', ''], ['backgroundColor']],
    focusedSelection: [focused, ['.cm-selectionBackground', ''], ['backgroundColor']],
    nativeSelection: ['.cm-content ::selection', ['.cm-line', '::selection'], ['backgroundColor']],
    panel: ['.cm-panels', ['.fixture-panel', ''], ['color', 'backgroundColor']],
    topPanel: ['.cm-panels.cm-panels-top', ['.cm-panels-top', ''], ['color', 'backgroundColor', 'borderBottomColor']],
    bottomPanel: ['.cm-panels.cm-panels-bottom', ['.cm-panels-bottom', ''], ['color', 'backgroundColor', 'borderTopColor']],
    activeLine: ['.cm-activeLine', ['.cm-activeLine', ''], ['backgroundColor']],
    gutter: ['.cm-gutters', ['.cm-gutters', ''], ['color', 'backgroundColor']],
    activeLineGutter: ['.cm-activeLineGutter', ['.cm-activeLineGutter', ''], ['backgroundColor']],
    foldPlaceholder: ['.cm-foldPlaceholder', ['.cm-foldPlaceholder', ''], ['color', 'backgroundColor']],
    tooltip: ['.cm-tooltip', ['.fixture-tip', ''], ['backgroundColor']],
    tooltipArrowBefore: ['.cm-tooltip .cm-tooltip-arrow:before', ['.cm-tooltip-arrow', '::before'], ['borderTopColor', 'borderBottomColor']],
    tooltipArrowAfter: ['.cm-tooltip .cm-tooltip-arrow:after', ['.cm-tooltip-arrow', '::after'], ['borderTopColor', 'borderBottomColor']],
    selectedCompletion: ['.cm-tooltip-autocomplete > ul > li[aria-selected]', ['.fixture-menu li', ''], ['color', 'backgroundColor']],
};
const general = {
    editor: {color: '6483acff'},
    content: {caretColor: '6950bbff'},
    cursor: {borderLeftColor: 'a97d87ff'},
    dropCursor: {borderLeftColor: '87a97dff'},
    selection: {backgroundColor: '124960ff'},
    nativeSelection: {backgroundColor: '81390eff'},
    panel: {color: 'b9d880ff', backgroundColor: '335577ff'},
    activeLine: {backgroundColor: '44556680'},
    gutter: {color: '664488ff'},
    activeLineGutter: {backgroundColor: '794633ff'},
    foldPlaceholder: {backgroundColor: '73a5a8ff'},
    tooltip: {backgroundColor: '663947ff'},
    tooltipArrowBefore: {borderTopColor: '891451ff'},
    tooltipArrowAfter: {borderBottomColor: '001f3dff'},
    selectedCompletion: {color: '334455ff'},
};
const specific = {
    focusedSelection: {backgroundColor: '12345680'},
    topPanel: {backgroundColor: '375777ff', borderBottomColor: '784398ff'},
    bottomPanel: {color: '446688ff', borderTopColor: '8d3270ff'},
};
const split = {
    editor: {backgroundColor: '354758ff'},
    gutter: {backgroundColor: '324543ff'},
    foldPlaceholder: {color: '012345ff'},
    selectedCompletion: {backgroundColor: '01234580'},
};
const layers = {general, specific, split};
const extensions = {theme: oneDarkTheme};
for (const [layer, rules] of Object.entries(layers)) {
    extensions[layer] = EditorView.theme(Object.fromEntries(Object.entries(rules).map(([role, props]) => [
        specs[role][0], Object.fromEntries(Object.entries(props).map(([prop, hex]) => [prop, `#${hex}`])),
    ])));
}

const slot = new Compartment();
const nativeDraw = new Compartment();
const panel = top => showPanel.of(() => ({dom: document.createElement('div'), top}));
const tip = showTooltip.of({pos: 1, arrow: true, create() {
    const dom = document.createElement('div');
    dom.className = 'fixture-tip';
    dom.textContent = 'Tip';
    return {dom};
}});
const doc = 'first word\nsecond line\nthird line';
const view = new EditorView({doc, selection: {anchor: 0, head: 4}, parent: document.body,
    extensions: [nativeDraw.of(drawSelection()), lineNumbers(), highlightActiveLine(), highlightActiveLineGutter(),
        codeFolding(), panel(true), panel(false), tip, slot.of([])]});
const fixture = (parent, classes, tag = 'div') => {
    const el = document.createElement(tag);
    el.className = classes;
    return parent.appendChild(el);
};
fixture(view.scrollDOM, 'fixture-cursor cm-cursor');
fixture(view.scrollDOM, 'fixture-drop cm-dropCursor');
fixture(view.dom, 'fixture-panel cm-panels');
const menu = fixture(view.dom, 'fixture-menu cm-tooltip cm-tooltip-autocomplete');
fixture(fixture(menu, '', 'ul'), '', 'li').setAttribute('aria-selected', 'true');
view.dispatch({effects: foldEffect.of({from: 13, to: 20})});

function rgba(css) {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(n => Number(n).toString(16).padStart(2, '0')).join('');
}
const setup = {
    layers,
    probes: Object.fromEntries(Object.entries(specs).map(([role, [, , props]]) => [role, props])),
};
const rows = [setup];
try {
    for (const [name, applied] of [
        ['light-baseline', []], ['theme', ['theme']], ['same-role-higher', ['general', 'theme']],
        ['same-role-lower', ['theme', 'general']], ['specific-role-lower', ['theme', 'general:high', 'specific:low']],
        ['partial-properties', ['specific', 'split', 'general', 'theme']], ['host-without-theme', ['general', 'specific', 'split']],
        ['removal', []],
    ]) {
        view.dispatch({effects: slot.reconfigure(applied.map(label => {
            const [id, level] = label.split(':');
            return level ? Prec[level](extensions[id]) : extensions[id];
        }))});
        const actual = {};
        for (const [role, [, [selector, pseudo], props]] of Object.entries(specs)) {
            const focus = role === 'focusedSelection';
            if (focus) view.focus();
            else view.contentDOM.blur();
            view.update([]);
            if (view.dom.classList.contains('cm-focused') !== focus) throw Error(`Unexpected focus: ${role}`);
            view.measure();
            // drawSelection hides the browser's native caret and selection.
            const native = role === 'content' || role === 'nativeSelection';
            if (native) view.dispatch({effects: nativeDraw.reconfigure([])});
            const element = selector ? view.dom.querySelector(selector) : view.dom;
            if (!element) throw Error(`Missing role: ${role}`);
            const css = getComputedStyle(element, pseudo || null);
            actual[role] = Object.fromEntries(props.map(prop => [prop, rgba(css[prop])]));
            if (native) view.dispatch({effects: nativeDraw.reconfigure(drawSelection())});
        }
        if (view.state.doc.toString() !== doc || view.state.selection.main.anchor !== 0 || view.state.selection.main.head !== 4)
            throw Error('View-color reconfiguration changed editor state');
        rows.push({name, applied, dark: view.state.facet(EditorView.darkTheme), actual});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
