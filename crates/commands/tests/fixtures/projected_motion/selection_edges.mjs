import * as c from '@codemirror/commands';
import {ChangeSet,EditorState,EditorSelection,Transaction} from '@codemirror/state';
import {EditorView,keymap,runScopeHandlers} from '@codemirror/view';

const doc = 'ab\ncd\nef\ngh\nij';
const inputs = [
    EditorSelection.fromJSON({ranges:[{anchor:7,head:8},{anchor:4,head:5},{anchor:3,head:5}],main:1}),
    // A stock replacement strictly covers the two endpoints. Mapping
    // retains their direction flags even though the stored endpoints cross.
    EditorSelection.single(4,5).map(ChangeSet.of({from:2,to:7,insert:'vwxyz'},doc.length)),
    EditorSelection.create([EditorSelection.undirectionalRange(5,3)]),
];
const ids = Object.keys(c).filter(id => /^(copyLine|splitLine|selectLine$|delete(Char|Group|Trailing)|indent(Selection|More|Less)|insert|toggle.*Comment|block(Unc|C)|line(Unc|C)|transpose)/.test(id) && id !== 'indentWithTab');
const groups = new Map();
for (const [input, selection] of inputs.entries()) for (const id of ids) {
    let tx=null, result;
    const view = new EditorView({parent:document.body,state:EditorState.create({doc,selection,
        extensions:[EditorState.allowMultipleSelections.of(true),keymap.of([{key:'F2',run:c[id]}]),
        EditorState.languageData.of(()=>[{commentTokens:{line:'//',block:{open:'/*',close:'*/'}}}])]}),
        dispatchTransactions(trs,v) {const t=trs[0]; tx=[t.changes.toJSON(),!!t.selection,t.annotation(Transaction.userEvent)??null,t.scrollIntoView]; v.update(trs);}});
    try { result=runScopeHandlers(view,new KeyboardEvent('keydown',{key:'F2'}),'editor'); } catch(e) {result=e.name;}
    const s=view.state.selection;
    const row=JSON.stringify({input,result,tx,doc:view.state.doc.toString(),main:s.mainIndex,ranges:s.ranges.map(r=>[r.from,r.to,r.anchor,r.head,r.assoc,r.undirectional])});
    if(!groups.has(row)) groups.set(row,[]);
    groups.get(row).push(id);
    view.destroy();
}
globalThis.nativeSupport=Array.from(groups,([row,ids])=>JSON.stringify({ids,...JSON.parse(row)}));
