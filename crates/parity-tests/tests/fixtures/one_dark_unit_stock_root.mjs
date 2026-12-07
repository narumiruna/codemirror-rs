// capture_browser_fixture.mjs <archives> <chrome> @codemirror/theme-one-dark,@codemirror/search,@codemirror/autocomplete <this file>
import {Compartment, Prec} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';
import {bracketMatching, codeFolding, foldEffect} from '@codemirror/language';
import {search, openSearchPanel, setSearchQuery, SearchQuery, highlightSelectionMatches} from '@codemirror/search';
import {autocompletion, startCompletion} from '@codemirror/autocomplete';
import {oneDarkTheme} from '@codemirror/theme-one-dark';

const theme = Prec.lowest(oneDarkTheme);
const fold = codeFolding(), find = search(), match = highlightSelectionMatches({highlightWordAroundCursor:true});
const brackets = bracketMatching(), tip = showTooltip.of({pos:3, arrow:true, create() {
    return {dom:Object.assign(document.createElement('div'), {className:'probe-tip',textContent:'Tip'})};
}});
const complete = autocompletion({override:[ctx => ({from:ctx.pos, options:[{label:'item'}]})]});
const bases = [fold, find, match, brackets, tip, complete];
const host = Prec.lowest(EditorView.theme({
    '.cm-searchMatch':{backgroundColor:'#163352', outline:'2px solid #789abc'},
    '.cm-selectionMatch':{backgroundColor:'#8b324a'},
    '&.cm-focused .cm-matchingBracket':{backgroundColor:'#56814a'},
}));
const configs = {
    themeFirst:[theme, bases], stockFirst:[bases, theme],
    split:[fold, match, tip, theme, find, brackets, complete],
    completionFirst:[complete, theme, fold, match, find, brackets, tip],
    normal:[bases, oneDarkTheme], host:[host, theme, bases], stockOnly:bases,
};
const slot = new Compartment(), peerSlot = new Compartment();
const doc = 'one(x) one\nfold me';
const open = ext => new EditorView({parent:document.body, doc, selection:{anchor:3}, extensions:ext});
const a = open(slot.of(configs.themeFirst));
a.dispatch({effects:[foldEffect.of({from:11,to:18}), setSearchQuery.of(new SearchQuery({search:'x'}))]});
openSearchPanel(a); a.focus(); startCompletion(a);
for (let i=0; i<80 && !a.dom.querySelector('.cm-tooltip-autocomplete li'); i++) await new Promise(r=>setTimeout(r,20));
const original = a.state, rows=[];
function color(css) {
    const [,r,g,b,alpha=1] = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    return [r,g,b,Math.round(alpha*255)].map(n=>Number(n).toString(16).padStart(2,'0')).join('');
}
function record(step) {
    a.measure();
    if (!a.hasFocus || a.state.doc.toString()!==doc || a.state.selection.main.head!==3) throw Error(step);
    const style = (sel, pseudo) => getComputedStyle(a.dom.querySelector(sel),pseudo);
    const fold = style('.cm-foldPlaceholder'), tip = style('.probe-tip'), find = style('.cm-searchMatch');
    const selected = '.cm-tooltip-autocomplete li[aria-selected="true"]';
    const menu = a.dom.querySelector('.cm-tooltip-autocomplete');
    const row = [step, color(fold.backgroundColor), color(fold.color), parseInt(fold.borderTopWidth),
        color(find.backgroundColor), color(style('.cm-selectionMatch:not(.cm-selectionMatch-main)').backgroundColor),
        color(style('.cm-matchingBracket').backgroundColor), color(tip.backgroundColor), color(tip.color),
        color(style('.probe-tip .cm-tooltip-arrow','::before').borderBottomColor), color(style(selected).backgroundColor)];
    menu.classList.add('cm-tooltip-autocomplete-disabled');
    row.push(color(style(selected).backgroundColor)); menu.classList.remove('cm-tooltip-autocomplete-disabled');
    row.push(find.outlineStyle==='none' ? '-' : `${parseInt(find.outlineWidth)}:${color(find.outlineColor)}`);
    rows.push(row.join(' '));
}
record('opens');
const b = open(peerSlot.of(configs.stockFirst)); record('peer');
b.dispatch({effects:peerSlot.reconfigure(configs.split)}); record('peer-split');
b.destroy(); record('peer-closes');
if (original!==a.state) throw Error('peer changed target state');
for (const name of ['stockFirst','themeFirst','split','completionFirst','normal','host','stockOnly']) {
    a.dispatch({effects:slot.reconfigure(configs[name])}); record(name);
}
a.destroy(); globalThis.nativeSupport = rows;
