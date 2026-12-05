import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {codeFolding, foldEffect} from '@codemirror/language';
import {Prec} from '@codemirror/state';
import {EditorView} from '@codemirror/view';

const theme = Prec.lowest(oneDarkTheme), folding = codeFolding();
const open = (parent, extensions) => {
    const view = new EditorView({parent, doc: 'abc', extensions});
    view.dispatch({effects: foldEffect.of({from:1, to:3})});
    return view;
};
function paint(view) {
    const placeholder = view.contentDOM.querySelector('.cm-foldPlaceholder');
    if (placeholder.textContent !== '…' || view.state.doc.toString() !== 'abc') throw Error('fold or document changed');
    const style = getComputedStyle(placeholder);
    return [style.backgroundColor, style.color, style.borderTopWidth];
}
const a = open(document.body, [theme, folding]);
const rows = [{step:'A opens, theme first', a:paint(a)}];
const b = open(document.body, [folding, theme]);
rows.push({step:'B joins same root, stock first', a:paint(a), b:paint(b)});
b.destroy();
rows.push({step:'B closes', a:paint(a)});
const isolated = document.body.appendChild(document.createElement('div')).attachShadow({mode:'open'});
const c = open(isolated, [theme, folding]);
rows.push({step:'C alone in shadow root', a:paint(a), c:paint(c)});
c.destroy(); a.destroy();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
