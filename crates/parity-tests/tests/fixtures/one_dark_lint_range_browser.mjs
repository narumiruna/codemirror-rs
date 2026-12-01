// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/lint.
import {syntaxHighlighting} from '@codemirror/language';
import {closeLintPanel, linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';

const doc = '😀 alpha beta .';
const point = doc.indexOf('.');
const diagnostics = ['alpha', 'beta'].map(message => {
    const from = doc.indexOf(message);
    return {from, to: from + message.length, message, severity: 'warning'};
});
diagnostics.push({from: point, to: point, message: 'point', severity: 'warning'});
const encoder = new TextEncoder();
const toBytes = pos => encoder.encode(doc.slice(0, pos)).length;
const results = [{doc, diagnostics: diagnostics.map(({from, to, message}) =>
    [toBytes(from), toBytes(to), message])}];
const appearance = new Compartment();
const view = new EditorView({
    doc, parent: document.body, extensions: [linter(null), appearance.of([])],
});
const setAppearance = extension => view.dispatch({effects: appearance.reconfigure(extension)});
const select = message => {
    const row = [...view.dom.querySelectorAll('.cm-panel-lint [role=option]')]
        .find(item => item.textContent === message);
    if (!row) throw new Error(`Missing diagnostic row: ${message}`);
    row.click();
};

try {
    view.dispatch(setDiagnostics(view.state, diagnostics));
    for (const [name, action] of [
        ['before-open', () => {}],
        ['light', () => openLintPanel(view)],
        ['dark-only', () => setAppearance(EditorView.theme({}, {dark: true}))],
        ['one-dark', () => setAppearance(oneDarkTheme)],
        ['point-row', () => select('point')],
        ['range-row', () => select('beta')],
        ['cursor-away', () => view.dispatch({selection: {anchor: 0}})],
        ['highlight-only', () => setAppearance(syntaxHighlighting(oneDarkHighlightStyle))],
        ['closed', () => closeLintPanel(view)],
    ]) {
        action();
        if (view.state.doc.toString() !== doc) throw new Error(`Document changed: ${name}`);
        const panel = view.dom.querySelector('.cm-panel-lint');
        const marks = [...view.contentDOM.querySelectorAll('.cm-lintRange-active')].map(mark => {
            const from = view.posAtDOM(mark);
            const background = getComputedStyle(mark).backgroundColor;
            const channels = /^rgba\((\d+), (\d+), (\d+), ([\d.]+)\)$/.exec(background);
            if (!channels) throw new Error(`Expected translucent RGB: ${background}`);
            const alpha = Math.round(Number(channels[4]) * 255);
            const rgba = [...channels.slice(1, 4).map(Number), alpha]
                .map(channel => channel.toString(16).padStart(2, '0')).join('');
            return [toBytes(from), toBytes(from + mark.textContent.length), rgba];
        });
        const {anchor, head} = view.state.selection.main;
        results.push({name, dark: view.state.facet(EditorView.darkTheme), panel: !!panel,
            row: panel?.querySelector('[aria-selected=true]')?.textContent ?? null,
            selection: [toBytes(anchor), toBytes(head)], marks});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = results.map(row => JSON.stringify(row));
