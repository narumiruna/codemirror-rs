// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/lint.
import {syntaxHighlighting} from '@codemirror/language';
import {closeLintPanel, linter, openLintPanel, setDiagnostics} from '@codemirror/lint';
import {Compartment} from '@codemirror/state';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

function colors(element) {
    const rgba = css => {
        const [, r, g, b, a = '1'] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
        return [Number(r), Number(g), Number(b), Math.round(Number(a) * 255)]
            .map(value => value.toString(16).padStart(2, '0')).join('');
    };
    const style = getComputedStyle(element);
    return {foreground: rgba(style.color), background: rgba(style.backgroundColor)};
}

// Get the focus colors independently of the panel selector and platform.
const probe = document.body.appendChild(document.createElement('span'));
probe.style.color = 'HighlightText';
probe.style.backgroundColor = 'Highlight';
const systemSelection = colors(probe);
probe.remove();

const doc = 'alpha beta';
const diagnostics = ['alpha', 'beta'].map(message => ({
    from: doc.indexOf(message), to: doc.indexOf(message) + message.length,
    message, severity: 'warning', actions: [{name: 'Fix', apply() { throw Error('unexpected action'); }}],
}));
const slot = new Compartment();
const view = new EditorView({doc, parent: document.body, extensions: [linter(null), slot.of([])]});
const rows = [{doc, diagnostics: diagnostics.map(({from, to, message}) => [from, to, message]), systemSelection}];
const dark = EditorView.theme({}, {dark: true});
const panelOverride = EditorView.theme({'.cm-panels.cm-panels-bottom': {color: '#13579b'}});
const highlight = syntaxHighlighting(oneDarkHighlightStyle);
try {
    view.dispatch(setDiagnostics(view.state, diagnostics));
    openLintPanel(view);
    let selected = 'alpha';
    for (const [name, extension, focus, select] of [
        ['light-list', [], 'list'],
        ['light-editor', [], 'editor'],
        ['dark-list', dark, 'list'],
        ['dark-action', dark, 'action'],
        ['theme-action', oneDarkTheme, 'action'],
        ['theme-list', oneDarkTheme, 'list'],
        ['theme-override', [panelOverride, oneDarkTheme], 'editor', 'beta'],
        ['combined-editor', oneDark, 'editor'],
        ['combined-list', oneDark, 'list'],
        ['highlight-only', highlight, 'editor'],
        ['removed', [], 'editor'],
    ]) {
        const previous = view.state.selection;
        view.dispatch({effects: slot.reconfigure(extension)});
        if (!view.state.selection.eq(previous)) throw Error(`Theme moved selection: ${name}`);
        const panel = view.dom.querySelector('.cm-panels-bottom');
        const list = panel.querySelector('.cm-panel-lint ul[role=listbox]');
        const items = [...list.querySelectorAll('li[role=option]')];
        if (items.length !== diagnostics.length) throw Error(`Missing rows: ${name}`);
        if (select) {
            items.find(item => item.querySelector('.cm-diagnosticText').textContent === select).click();
            selected = select;
        }
        const active = items.find(item => item.querySelector('.cm-diagnosticText').textContent === selected);
        if (!active?.matches('[aria-selected=true]') || list.getAttribute('aria-activedescendant') !== active.id) {
            throw Error(`Missing selected row: ${name}`);
        }
        const target = focus === 'list' ? list : focus === 'editor' ? view.contentDOM : active.querySelector('button');
        target.focus();
        if (document.activeElement !== target || view.state.doc.toString() !== doc) throw Error(`Wrong focus or text: ${name}`);
        const {anchor, head} = view.state.selection.main;
        rows.push({name, focus, selected, dark: view.state.facet(EditorView.darkTheme),
            selection: [anchor, head], panel: colors(panel), options: items.map(item => {
                const key = item.querySelector('button.cm-diagnosticAction > u');
                return {message: item.querySelector('.cm-diagnosticText').textContent,
                    selected: item.matches('[aria-selected=true]'), ...colors(item), accessKey: key.textContent,
                    underline: getComputedStyle(key).textDecorationLine === 'underline'};
            })});
    }
    closeLintPanel(view);
    if (view.dom.querySelector('.cm-panel-lint')) throw Error('panel did not close');
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
