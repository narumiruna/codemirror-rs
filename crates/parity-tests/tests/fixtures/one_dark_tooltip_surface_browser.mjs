// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/autocomplete.
import {Compartment, Prec} from '@codemirror/state';
import {autocompletion, startCompletion} from '@codemirror/autocomplete';
import {syntaxHighlighting} from '@codemirror/language';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, showTooltip} from '@codemirror/view';

const hex = css => {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(value => Number(value).toString(16).padStart(2, '0')).join('');
};
const host = '254060ff';
const colors = {root: 'c8793bff', text: '658fb4ff', fill: 'b38944ff', clear: '00000000',
    selectedFill: '84623aff', selectedText: 'b0eae9ff'};
const layers = {
    theme: oneDarkTheme,
    highlight: syntaxHighlighting(oneDarkHighlightStyle),
    dark: EditorView.theme({}, {dark: true}),
    root: EditorView.theme({'&': {color: `#${colors.root}`}}),
    text: EditorView.theme({'.cm-tooltip': {color: `#${colors.text}`}}),
    fill: EditorView.theme({'.cm-tooltip': {backgroundColor: `#${colors.fill}`}}),
    clear: EditorView.theme({'.cm-tooltip': {backgroundColor: `#${colors.clear}`}}),
    selectedFill: EditorView.theme({'.cm-tooltip-autocomplete > ul > li[aria-selected]': {backgroundColor: `#${colors.selectedFill}`}}),
    selectedText: EditorView.theme({'.cm-tooltip-autocomplete > ul > li[aria-selected]': {color: `#${colors.selectedText}`}}),
};
const install = label => {
    const [layer, precedence] = label.split(':');
    return precedence ? Prec[precedence](layers[layer]) : layers[layer];
};
const container = document.body.appendChild(document.createElement('div'));
container.style.color = `#${host}`;
const slot = new Compartment();
const tooltip = showTooltip.of({pos: 0, create() {
    const dom = document.createElement('div');
    dom.className = 'surface-probe';
    dom.textContent = 'Tooltip body';
    return {dom};
}});
const completion = autocompletion({activateOnTyping: false, override: [() => ({
    from: 0, options: [{label: 'card'}, {label: 'carry'}],
})]});
const view = new EditorView({doc: 'ca', selection: {anchor: 2}, parent: container,
    extensions: [tooltip, completion, slot.of([])]});
const rows = [{host, colors}];
try {
    view.focus();
    if (!startCompletion(view)) throw Error('Completion did not start');
    const unselected = '.cm-tooltip-autocomplete li:not([aria-selected])';
    for (let step = 0; step < 40 && !view.dom.querySelector(unselected); step++)
        await new Promise(resolve => setTimeout(resolve, 20));
    for (const [name, applied] of [
        ['stock-ignores-root-foreground', ['theme', 'root:high']],
        ['light-host-baseline', []],
        ['light-inherits-editor', ['root']],
        ['highlight-only', ['highlight', 'root']],
        ['appearance-only', ['dark', 'root']],
        ['dark-tooltip-override', ['dark', 'text:low', 'fill', 'root']],
        ['stock-overrides-lower-fill', ['theme', 'fill:low', 'text:low', 'root']],
        ['higher-fill', ['fill:high', 'theme', 'root']],
        ['explicit-transparent-fill', ['clear:high', 'theme']],
        ['remove-theme-keep-dark', ['dark']],
        ['light-tooltip-override', ['text', 'fill', 'root']],
        ['dark-selected-fill-override', ['dark', 'selectedFill']],
        ['light-selected-text-override', ['selectedText']],
        ['one-dark-mixed-selected-precedence', ['theme', 'selectedFill:low', 'selectedText:high']],
        ['removal', []],
    ]) {
        view.dispatch({effects: slot.reconfigure(applied.map(install))});
        if (view.state.doc.toString() !== 'ca' || view.state.selection.main.anchor !== 2 || view.state.selection.main.head !== 2)
            throw Error(`Tooltip paint changed editor state: ${name}`);
        const read = selector => {
            const node = view.dom.querySelector(selector);
            if (!node?.isConnected) throw Error(`Missing ${selector}: ${name}`);
            return getComputedStyle(node);
        };
        const surface = css => [hex(css.color), hex(css.backgroundColor)];
        const selectedRow = '.cm-tooltip-autocomplete li[aria-selected]';
        const menu = view.dom.querySelector('.cm-tooltip-autocomplete');
        const selected = surface(read(selectedRow));
        // Exercise the pinned CSS state without scheduling another provider.
        menu.classList.add('cm-tooltip-autocomplete-disabled');
        const disabledSelected = surface(read(selectedRow));
        menu.classList.remove('cm-tooltip-autocomplete-disabled');
        rows.push({name, applied, dark: view.state.facet(EditorView.darkTheme),
            tooltip: surface(read('.surface-probe')),
            completion: surface(read('.cm-tooltip-autocomplete')),
            ordinaryLabel: hex(read(unselected).color), selected, disabledSelected});
    }
} finally {
    view.destroy();
    container.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
