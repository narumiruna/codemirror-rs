// Capture from the workspace root (Chrome 158, macOS):
// node crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs <archive-root> <chrome> @codemirror/theme-one-dark crates/theme-one-dark/tests/fixtures/native_selection_scope.mjs crates/parity-tests/tests/fixtures/capture_static_browser_driver.mjs
import {Compartment} from '@codemirror/state';
import {Decoration, EditorView, WidgetType, drawSelection, showPanel} from '@codemirror/view';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {syntaxHighlighting} from '@codemirror/language';

class BlockWidget extends WidgetType {
    toDOM(view) {
        const dom = view.dom.ownerDocument.createElement('div');
        dom.className = 'test-block';
        const input = dom.ownerDocument.createElement('input');
        input.setAttribute('aria-label', 'Block widget');
        input.value = 'Block widget';
        input.style.color = '#112233';
        dom.append(input);
        return dom;
    }
}

const marks = Decoration.set([
    Decoration.widget({block: true, side: -1, widget: new BlockWidget()}).range(0),
    Decoration.mark({class: 'test-inline'}).range(0, 3),
], true);
const panel = view => {
    const dom = view.dom.ownerDocument.createElement('div');
    dom.className = 'test-panel';
    dom.textContent = 'Panel';
    return {dom, top: true};
};
const theme = new Compartment(), drawing = new Compartment();
const draw = drawSelection({cursorBlinkRate: 0});
const host = EditorView.theme({'.cm-content ::selection': {backgroundColor: '#12345680'}});
const clear = EditorView.theme({'.cm-content ::selection': {backgroundColor: 'transparent'}});
const doc = 'one dark';
const view = new EditorView({doc, parent: document.body, selection: {anchor: 0, head: 3},
    extensions: [theme.of([]), drawing.of([]), EditorView.decorations.of(marks), showPanel.of(panel)],
});

function rgba(css) {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Unexpected color: ${css}`);
    return [...match.slice(1, 4).map(Number), Math.round(Number(match[4] ?? 1) * 255)]
        .map(byte => byte.toString(16).padStart(2, '0')).join('');
}

const records = [];
try {
    view.focus();
    const targets = ['.cm-content', '.cm-line', '.test-inline', '.test-block', '.test-panel']
        .map(selector => view.dom.querySelector(selector));
    const [content, line, inline, block, panelNode] = targets;
    const control = block.querySelector('input');
    const system = document.createElement('span');
    system.style.backgroundColor = 'Highlight';
    document.body.append(system);
    const systemHighlight = rgba(getComputedStyle(system).backgroundColor);
    system.remove();
    if (content !== view.contentDOM || line.parentElement !== content || !line.contains(inline) ||
        block.parentElement !== content || block.closest('.cm-line') || content.contains(panelNode)) {
        throw Error('Unexpected selection target structure');
    }
    for (const [name, extensions, drawn] of [
        ['theme', oneDarkTheme, false],
        ['theme-drawn', oneDarkTheme, true],
        ['host-before-theme-drawn', [host, oneDarkTheme], true],
        ['theme-before-host-drawn', [oneDarkTheme, host], true],
        ['host-before-theme-native', [host, oneDarkTheme], false],
        ['clear-before-theme-drawn', [clear, oneDarkTheme], true],
        ['highlight-only', syntaxHighlighting(oneDarkHighlightStyle), false],
        ['bare-drawn', [], true],
        ['bare', [], false],
    ]) {
        view.dispatch({effects: [theme.reconfigure(extensions), drawing.reconfigure(drawn ? draw : [])]});
        view.measure();
        const {anchor, head} = view.state.selection.main;
        if (!view.hasFocus || anchor !== 0 || head !== 3 || view.state.doc.toString() !== doc ||
            Boolean(view.dom.querySelector('.cm-selectionBackground')) !== drawn ||
            !targets.every(node => view.dom.contains(node))) {
            throw Error(`Unexpected state: ${name}`);
        }
        const entries = targets.map(node => {
            const style = getComputedStyle(node, '::selection');
            // Transparent CSSOM output alone does not distinguish a transparent rule from an unset one.
            return rgba(style.backgroundColor);
        });
        control.focus();
        control.setSelectionRange(0, 5);
        if (document.activeElement !== control) throw Error(`Embedded control did not take focus: ${name}`);
        const fill = rgba(getComputedStyle(control, '::selection').backgroundColor);
        const caret = rgba(getComputedStyle(control).caretColor);
        records.push([name, ...entries, systemHighlight, fill, caret].join('\t'));
        view.focus();
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = records;
