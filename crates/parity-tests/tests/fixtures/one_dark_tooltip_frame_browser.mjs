// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment, Prec} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, repositionTooltips, showTooltip, tooltips} from '@codemirror/view';

const palette = {fill: '943dedff', edge: '8b542eff', inner: '437abcff', clear: '00000000'};
const layers = {
    theme: oneDarkTheme,
    dark: EditorView.theme({}, {dark: true}),
    fill: EditorView.theme({'.cm-tooltip': {backgroundColor: `#${palette.fill}`}}),
    edge: EditorView.theme({'.cm-tooltip .cm-tooltip-arrow:before': {borderTopColor: `#${palette.edge}`}}),
    inner: EditorView.theme({'.cm-tooltip .cm-tooltip-arrow:after': {borderBottomColor: `#${palette.inner}`}}),
    clear: EditorView.theme({'.cm-tooltip .cm-tooltip-arrow:before': {borderBottomColor: `#${palette.clear}`}}),
};
const host = document.body.appendChild(document.createElement('div'));
host.style.cssText = 'position:absolute;left:0;top:50px;width:320px';
const slot = new Compartment();
const tooltip = (pos, above) => showTooltip.of({pos, above, strictSide: true, arrow: true, create() {
    const dom = document.createElement('div');
    dom.className = above ? 'above-probe' : 'below-probe';
    dom.textContent = 'Tooltip probe';
    return {dom, getCoords: () => ({left: 100, right: 102, top: 90, bottom: 102})};
}});
const view = new EditorView({doc: 'above\nbelow', parent: host,
    extensions: [tooltips({tooltipSpace: () => ({left: 0, right: 320, top: 0, bottom: 220})}),
        tooltip(0, true), tooltip(6, false), slot.of([])]});
const rows = [{palette}];
const rgba = css => {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(value => Number(value).toString(16).padStart(2, '0')).join('');
};
function installed(name) {
    const [layer, priority] = name.split(':');
    return priority ? Prec[priority](layers[layer]) : layers[layer];
}
function measure(side) {
    const node = view.dom.querySelector(`.${side}-probe.cm-tooltip-${side}`);
    if (!node?.isConnected) throw Error(`Missing placed tooltip: ${side}`);
    const body = getComputedStyle(node);
    const arrow = node.querySelector('.cm-tooltip-arrow');
    const edge = side === 'above' ? 'Top' : 'Bottom';
    const width = Number.parseFloat(body[`border${edge}Width`]);
    const layer = name => {
        const style = getComputedStyle(arrow, name);
        return rgba(style[`border${edge}Color`]);
    };
    return {
        fill: rgba(body.backgroundColor),
        border: width ? [width, rgba(body[`border${edge}Color`])] : null,
        arrow: [layer('::before'), layer('::after')],
    };
}
try {
    for (const [name, applied] of [
        ['light-base', []],
        ['light-fill-keeps-arrow', ['fill']],
        ['dark-base', ['dark']],
        ['dark-edge-override', ['dark', 'edge', 'inner']],
        ['one-dark', ['theme']],
        ['one-dark-wins-same-roles', ['theme', 'edge:low', 'inner:low']],
        ['placed-overrides', ['theme', 'edge:high', 'inner:high']],
        ['clear-one-edge', ['dark', 'fill:high', 'clear:high']],
        ['remove-theme-retain-dark', ['dark', 'fill']],
        ['remove-all', []],
    ]) {
        view.dispatch({effects: slot.reconfigure(applied.map(installed))});
        repositionTooltips(view);
        view.measure();
        rows.push({name, applied, above: measure('above'), below: measure('below')});
    }
} finally {
    view.destroy();
    host.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
