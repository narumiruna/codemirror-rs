// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/autocomplete.
import {Compartment} from '@codemirror/state';
import {EditorView} from '@codemirror/view';
import {syntaxHighlighting} from '@codemirror/language';
import {clearSnippet, snippet} from '@codemirror/autocomplete';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';

const template = '${1:left} + ${2:right}${0}';
const slot = new Compartment();
const view = new EditorView({parent: document.body, extensions: [slot.of(oneDarkTheme)]});
const rows = [{template}];
try {
    snippet(template)(view, null, 0, 0);
    const doc = view.state.doc.toString(), selection = view.state.selection;
    for (const [name, extension] of [
        ['one-dark', oneDarkTheme],
        ['light', []],
        ['highlight-only', syntaxHighlighting(oneDarkHighlightStyle)],
        ['dark-only', EditorView.theme({}, {dark: true})],
        ['one-dark-restored', oneDarkTheme],
        ['cleared', oneDarkTheme],
    ]) {
        view.dispatch({effects: slot.reconfigure(extension)});
        if (name === 'cleared' && !clearSnippet(view)) throw new Error('No snippet to clear');
        if (view.state.doc.toString() !== doc || !view.state.selection.eq(selection)) {
            throw new Error(`Unexpected document or selection: ${name}`);
        }
        const fields = [...view.contentDOM.querySelectorAll('.cm-snippetField')].map(mark => {
            const from = view.posAtDOM(mark);
            const to = from + mark.textContent.length;
            const background = getComputedStyle(mark).backgroundColor;
            const channels = /^rgba\((\d+), (\d+), (\d+), ([\d.]+)\)$/.exec(background);
            if (!channels) throw new Error(`Expected translucent RGB at ${from}: ${background}`);
            const alpha = Math.round(Number(channels[4]) * 255);
            const rgba = [...channels.slice(1, 4).map(Number), alpha]
                .map(channel => channel.toString(16).padStart(2, '0')).join('');
            return {from, to, rgba};
        });
        if (fields.length !== (name === 'cleared' ? 0 : 2)) {
            throw new Error(`Unexpected snippet mark count: ${name}`);
        }
        const {anchor, head} = view.state.selection.main;
        rows.push({name, doc, anchor, head, fields});
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
