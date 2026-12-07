// Capture with capture_browser_fixture.mjs and the pinned Commands dependency graph.
import {EditorState, Transaction} from '@codemirror/state';
import {EditorView, keymap, runScopeHandlers} from '@codemirror/view';
import * as c from '@codemirror/commands';

const original = {doc:'ab\ncd\nef\ngh\nij',selection:{ranges:[{anchor:9,head:11},{anchor:1,head:2}],main:0}};
const fields = {history:c.historyField};
let time=1000; Date.now=()=>time;
const commands=Object.keys(c).filter(n=>typeof c[n]=='function'&&!['history','undoDepth','redoDepth','canUndoSelection','canRedoSelection'].includes(n));
if(commands.length!=102) throw new Error('Commands export count');
const cases = [
    commands.map(name=>[name]),
    [['undo','redo'],['undoSelection','redoSelection'],['selectAll','undoSelection','redoSelection'],['cursorCharRight','save','undoSelection','redoSelection'],
     ['simplifySelection','save','undoSelection','save','redoSelection','undo','redo'],['save','selectAll','save','undoSelection'],['save','undo','save','redo'],['selectSyntaxRight','selectCharForwardLogical','save','selectCharBackwardLogical','undoSelection'],['simplifySelection','undoSelection','map','save','redoSelection','undo','redo']]
].flat();
const rows=[], states=[], transactions=[];
function index(table, value) {const encoded=JSON.stringify(value); let i=table.indexOf(encoded); if(i<0){i=table.length;table.push(encoded);}return i;}
const decorated = {...original,doc:'()\nc \nef\ngh\nij'};
for(const [start,actions,readonly,limit] of [...cases.map(actions=>[original,actions]), [original,['selectSyntaxRight','selectCharRight'],false,'signed-visual-extension'], ...commands.map(n=>[original,[n],true]),
  ...['cursorMatchingBracket','selectMatchingBracket','deleteTrailingWhitespace'].map(n=>[decorated,[n,'save','undo','redo']])]) {
    const traces=[];
    const bindings=actions.filter(n=>n!='save'&&n!='map').map((n,i)=>({key:`F${i+1}`,run:c[n]}));
    const extensions=[EditorState.allowMultipleSelections.of(true), c.history(),keymap.of([...c.defaultKeymap,...bindings])];
    const mount = (wire,ro=false) => new EditorView({parent:document.body,state:EditorState.fromJSON(wire,{extensions:[extensions,EditorState.readOnly.of(ro)]},fields),
        dispatchTransactions(trs,view){for(const tr of trs) traces.push({changes:tr.changes.toJSON(),selection:tr.selection?.toJSON(),scroll:tr.scrollIntoView,event:tr.annotation(Transaction.userEvent)}); view.update(trs);}});
    let view=mount(start), count=0;
    const steps=[];
    for(const op of ['moveLineUp',...actions]) {
        if(readonly && steps.length==1) {const wire=view.state.toJSON(fields); view.destroy();view=mount(wire,true);}
        time=1000+steps.length*10;
        traces.length=0;
        let handled;
        if(op=='save') {const saved=view.state.toJSON(fields); view.destroy();view=mount(saved);}
        else if(op=='map') {view.dispatch({changes:{from:0,insert:'!'},annotations:Transaction.addToHistory.of(false),userEvent:'input.external'});}
        else {const move=steps.length==0; try {handled=runScopeHandlers(view,new KeyboardEvent('keydown',move?{key:'ArrowUp',altKey:true}:{key:`F${++count}`}), 'editor');} catch(e) {handled=e.name;}}
        steps.push({op,handled,transactions:index(transactions,traces),state:index(states,view.state.toJSON(fields))});
    }
    rows.push(JSON.stringify({start,readonly,limit,steps})); view.destroy();
}
globalThis.nativeSupport=[JSON.stringify({states:states.map(s=>JSON.parse(s)),transactions:transactions.map(s=>JSON.parse(s))}),...rows];
