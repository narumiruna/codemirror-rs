// Capture with capture_browser_fixture.mjs and capture_static_browser_driver.mjs.
import * as c from '@codemirror/commands';
import {EditorSelection, EditorState, Transaction, StateEffect} from '@codemirror/state';
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';

const nonCommands = new Set(['defaultKeymap','standardKeymap','emacsStyleKeymap','historyKeymap','indentWithTab',
    'history','historyField','invertedEffects','isolateHistory','canUndoSelection','canRedoSelection','undoDepth','redoDepth']);
const sources = [], histories = [];
function index(table, item) {
    const wire = JSON.stringify(item);
    if (!table.includes(wire)) table.push(wire);
    return table.indexOf(wire);
}
const groups = new Map(), marker = StateEffect.define();
const range = r => [r.anchor,r.head,r.assoc,r.bidiLevel,r.goalColumn ?? null];
const selection = s => s && [s.mainIndex,...s.ranges.map(range)];
const scrolling = EditorView.scrollIntoView(0).type;
const scroll = t => t ? [range(t.range),t.x,t.y,t.xMargin,t.yMargin] : null;
const plan = tr => [tr.changes.toJSON(),selection(tr.selection) ?? null,tr.annotation(Transaction.userEvent) ?? null,
    tr.scrollIntoView,tr.effects.filter(e => e.is(marker)).length,...tr.effects.filter(e=>e.is(scrolling)).map(e=>scroll(e.value))];
const stored = (anchor,head=anchor) => ({ranges:[{anchor,head}],main:0});
for (const [id, command] of Object.entries(c)) {
    if (nonCommands.has(id)) continue;
    for (const replace of [false,true]) {
        let doc = 'top  \n  (fooBar baz)  \nend', sel = stored(9);
        if (/MatchingBracket/.test(id)) sel = stored(8);
        if (id === 'lineUncomment') doc = 'top  \n  // fooBar baz  \nend';
        if (id === 'blockUncomment') {doc = 'top  \n  /* foo */ baz\nend'; sel = stored(11,14);}
        if (id === 'simplifySelection') sel = stored(9,12);
        const edit = {changes:[doc.length-1,[1,'Ω']],startSelection:stored(2),selectionsAfter:[stored(3)]};
        // Hand-authored branches. A field restore does not require commands to
        // have produced these edits or the two independent selection stacks.
        const source = {doc,selection:sel,history:{done:[edit],undone:[edit]}};
        let hooks = [], tx = null, vertical = [];
        const extensions = [c.history(), EditorState.allowMultipleSelections.of(true), keymap.of([{key:'F2',run:command}]),
            EditorState.languageData.of(() => [{commentTokens:{line:'//',block:{open:'/*',close:'*/'}}}]),
            EditorState.transactionFilter.of(tr => {
                hooks.push(['filter',...plan(tr)]);
                return replace ? {changes:{from:0,insert:'!'}, selection:{anchor:1}, userEvent:'replacement'} : tr;
            }),
            EditorState.transactionExtender.of(tr => {hooks.push(['extend',...plan(tr)]); return {effects:marker.of(1)};})];
        const view = new EditorView({parent:document.body,state:EditorState.fromJSON(source,{extensions},{history:c.historyField}),
            dispatchTransactions(trs,v) { if(trs.length !== 1 || tx) throw Error(id); tx=plan(trs[0]); v.update(trs); }});
        let page = null;
        if (/Page/.test(id)) {
            view.dom.style.height='44px';
            const bounds=view.scrollDOM.getBoundingClientRect(), caret=view.coordsAtPos(view.state.selection.main.head);
            page = [view.scrollDOM.clientHeight,view.scrollDOM.scrollHeight,innerHeight,view.defaultLineHeight,bounds.top,bounds.bottom,caret.top,caret.bottom];
        }
        const move = view.moveVertically.bind(view);
        view.moveVertically = (s,forward,dist) => { const r=move(s,forward,dist); vertical.push([range(s),forward,dist ?? null,range(r)]); return r; };
        const now = Date.now;
        let handled;
        try {
            Date.now = () => 1000;
            handled = runScopeHandlers(view,new KeyboardEvent('keydown',{key:'F2'}),'editor');
        } finally { Date.now = now; }
        const result = JSON.stringify({replace,source:index(sources,source),handled,tabFocus:view.inputState.tabFocusMode,page,vertical,hooks,tx,doc:view.state.doc.toString(),selection:selection(view.state.selection),pendingScroll:scroll(view.viewState.scrollTarget),
            history:index(histories,view.state.toJSON({history:c.historyField}).history)});
        if (!groups.has(result)) groups.set(result, []);
        groups.get(result).push(id);
        view.destroy();
    }
}
globalThis.nativeSupport = [JSON.stringify({sources:sources.map(s => JSON.parse(s)),histories:histories.map(s => JSON.parse(s))}),
    ...Array.from(groups, ([result,ids]) => JSON.stringify({ids,...JSON.parse(result)}))];
