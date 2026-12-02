// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/autocomplete.
import {clearSnippet, nextSnippetField, snippet} from '@codemirror/autocomplete';
import {syntaxHighlighting} from '@codemirror/language';
import {Compartment} from '@codemirror/state';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const template = '🦀(${1}) = ${2:word} + [${3}]${0}';
const slot = new Compartment();
const view = new EditorView({parent: document.body, extensions: [slot.of(oneDarkTheme)]});
const encoder = new TextEncoder();
const rows = [{template}];

function rgba(value) {
    const channels = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(value);
    if (!channels) throw new Error(`Expected RGB: ${value}`);
    return [...channels.slice(1, 4).map(Number), Math.round(Number(channels[4] ?? 1) * 255)]
        .map(channel => channel.toString(16).padStart(2, '0')).join('');
}

function markerStyle(mark) {
    const css = getComputedStyle(mark);
    if (css.borderLeftStyle !== 'dotted' || css.width !== '0px' ||
        css.verticalAlign !== 'text-top' || css.display !== 'inline-block') {
        throw new Error('Unexpected stock marker layout');
    }
    // Computed border widths are snapped to device pixels. Read the declared
    // width from the single matching stock rule for the native style instead.
    const rules = [...document.styleSheets].flatMap(sheet => [...sheet.cssRules])
        .filter(rule => rule.selectorText?.endsWith(' .cm-snippetFieldPosition') &&
            mark.matches(rule.selectorText));
    if (rules.length !== 1) throw new Error(`Expected one marker rule, got ${rules.length}`);
    return {
        color: rgba(css.borderLeftColor), width: parseFloat(rules[0].style.borderLeftWidth),
        height: parseFloat(css.height),
        margins: [css.marginTop, css.marginRight, css.marginBottom, css.marginLeft].map(parseFloat),
    };
}

try {
    snippet(template)(view, null, 0, 0);
    for (const [name, extension, fontPx] of [
        ['one-dark', oneDarkTheme, 20],
        ['light', [], 20],
        ['highlight-only', syntaxHighlighting(oneDarkHighlightStyle), 20],
        ['dark-only', EditorView.theme({}, {dark: true}), 20],
        ['one-dark-large-text', oneDarkTheme, 40],
        ['filled', oneDarkTheme, 40],
        ['emptied', oneDarkTheme, 40],
        ['next-field', oneDarkTheme, 20],
        ['cleared', oneDarkTheme, 20],
    ]) {
        view.contentDOM.style.fontSize = `${fontPx}px`;
        view.dispatch({effects: slot.reconfigure(extension)});
        if (name === 'filled') view.dispatch(view.state.replaceSelection('é'));
        if (name === 'emptied') {
            const to = view.state.selection.main.head;
            view.dispatch({changes: {from: to - 1, to}});
        }
        if (name === 'next-field' && !nextSnippetField(view)) throw new Error('No next field');
        if (name === 'cleared' && !clearSnippet(view)) throw new Error('No snippet to clear');

        const doc = view.state.doc.toString();
        const byte = pos => encoder.encode(doc.slice(0, pos)).length;
        const {anchor, head} = view.state.selection.main;
        const markers = [...view.contentDOM.querySelectorAll('.cm-snippetFieldPosition')];
        const positions = markers.map(mark => byte(view.posAtDOM(mark)));
        const styles = markers.map(markerStyle);
        if (!styles.every(style => JSON.stringify(style) === JSON.stringify(styles[0]))) {
            throw new Error(`Inconsistent marker styles: ${name}`);
        }
        const fields = [...view.contentDOM.querySelectorAll('.cm-snippetField')].map(mark => {
            const from = view.posAtDOM(mark);
            return [byte(from), byte(from + mark.textContent.length), rgba(getComputedStyle(mark).backgroundColor)];
        });
        rows.push({name, fontPx, doc, anchor: byte(anchor), head: byte(head), positions, fields, style: styles[0] ?? null});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
