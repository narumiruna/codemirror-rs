import {Compartment, Prec} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';
import {oneDarkTheme} from '@codemirror/theme-one-dark';

const slot = new Compartment();
const recolor = Prec.high(EditorView.theme({'.cm-tooltip': {
    borderTopColor: '#8b542e', borderRightColor: 'rgba(16, 64, 128, 0.5)',
}}));
const competing = EditorView.theme({'.cm-tooltip': {borderTopColor: '#ffffff'}});
const dark = EditorView.theme({}, {dark: true});
const tooltip = showTooltip.of({pos: 0, create() {
    return {dom: document.createElement('div')};
}});
const view = new EditorView({doc:'x', parent:document.body, extensions:[tooltip, slot.of([])]});
const rows = [];
function rgba(css) {
    const values = css.match(/[\d.]+/g).map(Number);
    const [r,g,b,a = 1] = values;
    return [r,g,b,Math.round(a * 255)].map(unit => unit.toString(16).padStart(2,'0')).join('');
}
try {
    for (const [name, extensions] of [
        ['light', []], ['recolor', [competing,recolor]], ['dark', [dark,recolor]],
        ['one dark', [oneDarkTheme,recolor]], ['light again', recolor], ['remove override', []],
    ]) {
        view.dispatch({effects:slot.reconfigure(extensions)});
        view.measure();
        const css = getComputedStyle(view.dom.querySelector('.cm-tooltip'));
        const edges = ['Top','Right','Bottom','Left'].map(side => {
            const width = Number.parseFloat(css[`border${side}Width`]);
            return width ? [width, rgba(css[`border${side}Color`])] : null;
        });
        rows.push(JSON.stringify({name,edges}));
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
