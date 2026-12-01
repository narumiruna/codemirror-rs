// Replay with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment, EditorSelection, EditorState, Prec} from '@codemirror/state';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {syntaxHighlighting} from '@codemirror/language';
import {EditorView, highlightActiveLine} from '@codemirror/view';

const viewTheme = new Compartment(), activeLine = new Compartment();
const paint = backgroundColor => EditorView.theme({'.cm-activeLine': {backgroundColor}});
const layers = {
    dark: EditorView.theme({}, {dark: true}),
    theme: oneDarkTheme,
    highlight: syntaxHighlighting(oneDarkHighlightStyle),
    lower: Prec.low(paint('#935027ff')),
    higher: Prec.high(paint('#40628480')),
    transparent: Prec.high(paint('transparent')),
};
const doc = 'alpha\nbeta\ngamma\ndelta';
const selection = EditorSelection.create([EditorSelection.range(1, 8), EditorSelection.cursor(19)]);
const view = new EditorView({doc, selection, parent: document.body,
    extensions: [EditorState.allowMultipleSelections.of(true), viewTheme.of([]), activeLine.of([])]});

function rgba(css) {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(n => Number(n).toString(16).padStart(2, '0')).join('');
}

const rows = [];
try {
    for (const [name, applied, enabled, focused] of [
        ['light-blurred', [], true, false],
        ['light-focused', [], true, true],
        ['dark-only', ['dark'], true, true],
        ['one-dark-focused', ['dark', 'theme'], true, true],
        ['one-dark-blurred', ['dark', 'theme'], true, false],
        ['lower-override', ['lower', 'theme'], true, false],
        ['higher-override', ['theme', 'higher'], true, false],
        ['transparent-override', ['theme', 'transparent'], true, true],
        ['active-lines-removed', ['theme'], false, true],
        ['one-dark-view-removed', ['dark'], true, false],
        ['highlighting-only', ['highlight'], true, false],
        ['all-theme-layers-removed', [], true, false],
    ]) {
        view.dispatch({effects: [viewTheme.reconfigure(applied.map(id => layers[id])),
            activeLine.reconfigure(enabled ? highlightActiveLine() : [])]});
        if (focused) view.focus();
        else view.contentDOM.blur();
        view.update([]);
        if (view.dom.classList.contains('cm-focused') !== focused) throw Error(`Unexpected focus: ${name}`);
        if (view.state.doc.toString() !== doc || !view.state.selection.eq(selection))
            throw Error(`The step changed document or selection: ${name}`);
        const lines = [...view.contentDOM.querySelectorAll('.cm-line')];
        if (lines.length !== view.state.doc.lines) throw Error(`Not all lines are mounted: ${name}`);
        const active = [];
        for (const line of lines) {
            const fill = rgba(getComputedStyle(line).backgroundColor);
            if (line.classList.contains('cm-activeLine')) active.push([view.posAtDOM(line), fill]);
            else if (fill !== '00000000') throw Error(`Inactive row has paint: ${name}`);
        }
        rows.push({name, applied, enabled, focused, active});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
