import * as stock from '@codemirror/theme-one-dark';
import {Compartment, EditorSelection, Prec, StateEffect} from '@codemirror/state';
import {EditorView, drawSelection, highlightActiveLine, highlightActiveLineGutter, lineNumbers, showPanel, showTooltip} from '@codemirror/view';
import {bracketMatching, codeFolding, foldEffect, syntaxHighlighting} from '@codemirror/language';
import {search, openSearchPanel, SearchQuery, setSearchQuery, highlightSelectionMatches} from '@codemirror/search';
import {autocompletion, startCompletion} from '@codemirror/autocomplete';
const {oneDark, oneDarkTheme, oneDarkHighlightStyle, color} = stock;
const darkOnly = EditorView.theme({}, {dark:true});
const rows = [{exports:Object.keys(stock), palette:color, highlightRules:oneDarkHighlightStyle.specs.length}];
const searchFixture = [search(),highlightSelectionMatches({minSelectionLength:1})];
const panel = top => showPanel.of(() => ({top, dom: document.createElement('div')}));
const tip = showTooltip.of({pos:1, arrow:true, strictSide:true, above:false, create:() => ({dom:Object.assign(document.createElement('div'), {textContent:'Tip', className:'tip'})})});
const stockExtensions = [codeFolding(), searchFixture, tip, autocompletion(), bracketMatching(), drawSelection({cursorBlinkRate:0}), lineNumbers(), highlightActiveLine(), highlightActiveLineGutter(), panel(true), panel(false)];
const doc = 'one one one\nabc\na(1)';
const selection = EditorSelection.single(0,3);
const slot = new Compartment();
const view = new EditorView({parent:document.body,doc,selection,extensions:slot.of([oneDarkTheme, stockExtensions])});
const fixture = (tag, parent, cls) => parent.appendChild(Object.assign(document.createElement(tag),{className:cls}));
const paints = (el,pseudo,keys) => {
  if (!el) throw Error(`No element for ${keys}`);
  const cs = el.ownerDocument.defaultView.getComputedStyle(el,pseudo);
  return Object.fromEntries(keys.map(k=>[k,cs[k]]));
};
for (const [label, extensions] of [
 ['normal theme first',[oneDarkTheme,stockExtensions]],
 ['normal stock first',[stockExtensions, oneDarkTheme]],
 ['lowest stock first',[stockExtensions, Prec.lowest(oneDarkTheme)]],
 ['lowest theme first',[Prec.lowest(oneDarkTheme),stockExtensions]],
 ['all lowest stock first',Prec.lowest([stockExtensions,oneDarkTheme])],
 ['all lowest theme first',Prec.lowest([oneDarkTheme,stockExtensions])],
 ['dark-only',[stockExtensions,darkOnly]],
 ['highlight only',[stockExtensions,syntaxHighlighting(oneDarkHighlightStyle)]],
 ['combined',[stockExtensions,oneDark]],
 ['removed',stockExtensions],
]) {
 view.dispatch({effects:[slot.reconfigure(extensions),setSearchQuery.of(new SearchQuery({search:'one'})),foldEffect.of({from:13,to:15})]});
 openSearchPanel(view);
 view.focus(); view.measure();
 if (!view.hasFocus || view.state.doc.toString() !== doc || !selection.eq(view.state.selection)) throw Error(label);
 const menu = fixture('div',view.dom,'cm-tooltip cm-tooltip-autocomplete');
 const ul = fixture('ul',menu,'');
 const selected = fixture('li',ul,''); selected.setAttribute('aria-selected','true');
 const falseRow = fixture('li',ul,''); falseRow.setAttribute('aria-selected','false');
 const ordinary = fixture('li',ul,'');
 const completion = [selected,falseRow,ordinary].map(el=>paints(el,null,['color','backgroundColor']));
 menu.classList.add('cm-tooltip-autocomplete-disabled');
 const disabled = paints(selected,null,['color','backgroundColor']);
 menu.remove();
 const q = sel => view.dom.querySelector(sel);
 const read = (sel,...props) => paints(q(sel),null,props);
 rows.push({label,dark:view.state.facet(EditorView.darkTheme),
  root:read('.cm-scroller','color'),
  fold:read('.cm-foldPlaceholder','backgroundColor','color','borderTopWidth'),
  find:read('.cm-searchMatch:not(.cm-searchMatch-selected)','backgroundColor','outlineColor','outlineWidth'),
  current:read('.cm-searchMatch-selected','backgroundColor','outlineColor','outlineWidth'),
  selectionMatch:read('.cm-selectionMatch','backgroundColor'),
  overlapTopology:{findAncestor:!!q('.cm-selectionMatch').closest('.cm-searchMatch'),findChild:!!q('.cm-selectionMatch').querySelector('.cm-searchMatch'),text:q('.cm-selectionMatch').textContent},
  tip:read('.tip','backgroundColor','color','borderTopWidth'),
  arrowBefore:paints(q('.tip .cm-tooltip-arrow'),'::before',['borderTopColor','borderBottomColor']),
  arrowAfter:paints(q('.tip .cm-tooltip-arrow'),'::after',['borderTopColor','borderBottomColor']),
  selection:read('.cm-selectionBackground','backgroundColor'),
  topPanel:read('.cm-panels-top','borderBottomColor','borderBottomWidth','backgroundColor','color'),
  bottomPanel:read('.cm-panels-bottom','borderTopColor','borderTopWidth','backgroundColor','color'),
  activeLine:read('.cm-activeLine','backgroundColor'),
  activeGutter:read('.cm-activeLineGutter','backgroundColor'),
  caret:read('.cm-content','caretColor'),
  complete:completion, disabled});
 view.dispatch({effects:setSearchQuery.of(new SearchQuery({search:'abc'}))});
 rows.at(-1).standaloneSelectionMatch = read('.cm-selectionMatch:not(.cm-searchMatch *)','backgroundColor');
}
view.destroy();
// Reconfigure while the real completion list stays open. Keep the bracket,
// tooltip, fold, and search witnesses in the other editor.
const completion = autocompletion({activateOnTyping:false, override:[() => ({from:0, options:[{label:'card'}, {label:'carry'}]})]});
const popup = new EditorView({parent:document.body,doc:'ca',selection:{anchor:2},extensions:slot.of([completion])});
popup.focus();
if (!startCompletion(popup)) throw Error('Completion did not start');
for (let i = 0; !popup.dom.querySelector('.cm-tooltip-autocomplete') && i < 80; i++) await new Promise(resolve => setTimeout(resolve,20));
for (const [label, ext] of [
 ['real completion normal',[completion,oneDarkTheme]],
 ['real completion base wins',[completion,Prec.lowest(oneDarkTheme)]],
 ['real completion theme wins',[Prec.lowest(oneDarkTheme),completion]],
 ['real completion removed',completion],
]) {
 popup.dispatch({effects:slot.reconfigure(ext)});
 const menu = popup.dom.querySelector('.cm-tooltip-autocomplete');
 const selected = menu.querySelector('li[aria-selected="true"]');
 const unselected = menu.querySelector('li:not([aria-selected])');
 const properties = ['color','backgroundColor'];
 const row = {label,dark:popup.state.facet(EditorView.darkTheme),menu:paints(menu,null,properties),selected:paints(selected,null,properties),unselected:paints(unselected,null,properties)};
 menu.classList.add('cm-tooltip-autocomplete-disabled');
 row.disabled = paints(selected,null,properties);
 menu.classList.remove('cm-tooltip-autocomplete-disabled');
 if (popup.state.doc.toString() !== 'ca' || popup.state.selection.main.anchor !== 2) throw Error(label);
 rows.push(row);
}
popup.destroy();

// Use a fresh document per case. style-mod keeps mounted rules and can share
// a constructed sheet among ShadowRoots in one document. Inert elements
// also let us test classes before their features can generate real elements.
const host = EditorView.theme({
 '.cm-tooltip': {color:'#c12345'},
 '.cm-foldPlaceholder': {borderTopColor:'#ab1234'},
 '.cm-tooltip .cm-tooltip-arrow:before': {borderTopColor:'#345678'},
 '.cm-tooltip .cm-tooltip-arrow:after': {borderBottomColor:'#765432'},
 '.cm-tooltip-autocomplete > ul > li[aria-selected]': {backgroundColor:'#456789'},
});
const specific = EditorView.theme({
 '.cm-searchMatch.cm-searchMatch-selected': {backgroundColor:'#245678', outline:'none'},
});
const low = Prec.lowest(oneDarkTheme);
for (const [label, extensions] of [
 ['theme only',low],
 ['selection only',[highlightSelectionMatches(),low]],
 ['find only',[search(),low]],
 ['idle tooltip',[showTooltip.of(null),low]],
 ['idle completion',[autocompletion(),low]],
 ['host overrides',[stockExtensions,host,Prec.lowest(specific),low]],
 ['lazy Find',darkOnly],
]) {
 const mount = document.body.appendChild(document.createElement('iframe'));
 const root = mount.contentDocument;
 const editor = new EditorView({parent:root.body,root,doc,selection,extensions});
 const fold = fixture('span',editor.dom,'cm-foldPlaceholder');
 const find = fixture('span',editor.dom,'cm-searchMatch');
 const current = fixture('span',editor.dom,'cm-searchMatch cm-searchMatch-selected');
 const match = fixture('span',editor.dom,'cm-selectionMatch');
 const menu = fixture('div',editor.dom,'cm-tooltip cm-tooltip-autocomplete');
 const selected = fixture('li',fixture('ul',menu,''),'');
 selected.setAttribute('aria-selected','true');
 const sample = phase => {
  const arrow = side => {
   const tip = fixture('div',editor.dom,`cm-tooltip cm-tooltip-${side}`);
   const el = fixture('div',tip,'cm-tooltip-arrow');
   const key = side === 'above' ? 'borderTopColor' : 'borderBottomColor';
   const value = ['::before','::after'].map(pseudo => paints(el,pseudo,[key])[key]);
   tip.remove();
   return value;
  };
  const properties = ['backgroundColor','color'];
  const active = paints(selected,null,properties);
  menu.classList.add('cm-tooltip-autocomplete-disabled');
  const disabled = paints(selected,null,properties);
  menu.classList.remove('cm-tooltip-autocomplete-disabled');
  rows.push({probe:label,phase,dark:editor.state.facet(EditorView.darkTheme),
   fold:paints(fold,null,[...properties,'borderTopWidth','borderTopColor']),
   find:paints(find,null,['backgroundColor','outlineWidth','outlineColor','outlineStyle']),
   current:paints(current,null,['backgroundColor','outlineWidth','outlineColor','outlineStyle']),
   match:paints(match,null,['backgroundColor']),
   menu:paints(menu,null,properties),above:arrow('above'),below:arrow('below'),active,disabled});
 };
 sample('initial');
 if (label === 'lazy Find') {
  openSearchPanel(editor);
  sample('opened');
  const later = Prec.lowest(EditorView.theme({'.cm-searchMatch': {backgroundColor:'#987654'}}));
  editor.dispatch({effects:StateEffect.appendConfig.of(later)});
  sample('later tied override');
 }
 editor.destroy();
 mount.remove();
}
globalThis.nativeSupport = rows.map(row=>JSON.stringify(row));
