// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment, Prec} from '@codemirror/state';
import {syntaxHighlighting} from '@codemirror/language';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, getPanel, panels, showPanel} from '@codemirror/view';

const declarations = {
    general: {panel: {color: '123456ff', backgroundColor: 'abcdef80',
        borderTopColor: 'a06215ff', borderBottomColor: '308e92ff'}},
    placed: {top: {backgroundColor: '335577ff', borderBottomColor: '00000000'},
        bottom: {color: '732fafff', borderTopColor: '8c1f21ff'}},
    different: {top: {borderBottomColor: '592583ff'}},
    editor: {editor: {color: '111faaff', backgroundColor: '4455ccff'}},
};
const selectors = {
    editor: '&', panel: '.cm-panels', top: '.cm-panels.cm-panels-top',
    bottom: '.cm-panels.cm-panels-bottom',
};
const layers = {
    theme: oneDarkTheme,
    preset: oneDark,
    highlight: syntaxHighlighting(oneDarkHighlightStyle),
    dark: EditorView.theme({}, {dark: true}),
};
for (const [name, roles] of Object.entries(declarations)) {
    layers[name] = EditorView.theme(Object.fromEntries(Object.entries(roles).map(([role, paint]) => [
        selectors[role], Object.fromEntries(Object.entries(paint).map(([prop, rgba]) => [prop, `#${rgba}`])),
    ])));
}
const rgba = css => {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(value => Number(value).toString(16).padStart(2, '0')).join('');
};
function measure(view, factory, parent) {
    const group = getPanel(view, factory)?.dom.parentElement;
    if (group?.parentElement !== parent) throw Error('Missing panel group in expected container');
    const style = getComputedStyle(group);
    const stroke = edge => {
        const width = Number.parseFloat(style[`border${edge}Width`]);
        return width ? [width, rgba(style[`border${edge}Color`])] : null;
    };
    return {foreground: rgba(style.color), background: rgba(style.backgroundColor),
        top: stroke('Top'), bottom: stroke('Bottom')};
}
function panel(top) {
    return () => {
        const dom = document.createElement('div');
        dom.textContent = 'Panel probe';
        return {dom, top};
    };
}
function install(label) {
    const [name, priority] = label.split(':');
    return priority ? Prec[priority](layers[name]) : layers[name];
}
const top = panel(true), bottom = panel(false);
const rows = [{declarations}];
for (const external of [false, true]) {
    const host = document.body.appendChild(document.createElement('div'));
    const topContainer = external ? host.appendChild(document.createElement('div')) : undefined;
    const bottomContainer = external ? host.appendChild(document.createElement('div')) : undefined;
    const slot = new Compartment();
    const view = new EditorView({doc: 'panel probe', parent: host, extensions: [
        showPanel.of(top), showPanel.of(bottom), panels({topContainer, bottomContainer}), slot.of([]),
    ]});
    try {
        for (const [step, applied] of [
            ['light', ['editor']],
            ['light-general', ['general']],
            ['light-placed', ['general:high', 'placed:low']],
            ['dark-with-border-colors', ['dark', 'general', 'placed']],
            ['one-dark', ['theme']],
            ['one-dark-generic-override', ['general:high', 'theme']],
            ['one-dark-placed-override', ['theme', 'placed:high', 'different:low']],
            ['one-dark-placed-tie', ['theme', 'different:high', 'placed:high']],
            ['one-dark-low-placed', ['theme', 'placed:low']],
            ['preset', ['preset']],
            ['theme-removed', ['dark']],
            ['highlight-only', ['highlight']],
            ['all-removed', []],
        ]) {
            view.dispatch({effects: slot.reconfigure(applied.map(install))});
            rows.push({step, external, applied,
                top: measure(view, top, topContainer ?? view.dom),
                bottom: measure(view, bottom, bottomContainer ?? view.dom)});
        }
    } finally {
        view.destroy();
        host.remove();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
