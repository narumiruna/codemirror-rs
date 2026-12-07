// Run in the pinned Chromium capture harness with @codemirror/commands.
import {EditorSelection,EditorState,Transaction} from '@codemirror/state';
import * as c from '@codemirror/commands';
const fields={history:c.historyField};
const sel=(anchor,head=anchor)=>({ranges:[{anchor,head}],main:0});
const base=(...selectionsAfter)=>({selectionsAfter});
const edit=(changes,startSelection,...selectionsAfter)=>({changes,startSelection,selectionsAfter});
const swapped={ranges:[{anchor:2,head:2},{anchor:0,head:2}],main:1};
const output=[];
for(const [name,done,undone,ops] of [
    ['missing edit selection',[edit([1,[1,'xx']],undefined)],[],['undo','redo','undo']],
    ['nullable fields',[{...base(sel(1)),changes:null,mapped:null,startSelection:null}],
        [{...edit([[1,'\ud800'],1],null),mapped:null}],['undoSelection','redo','undo','redoSelection']],
    ['interior selection entry',[edit([[1,'A'],1],sel(1)),base(sel(1),swapped),edit([1,[1,'B']],sel(0))],[],
        ['undo','undo','undoSelection','undoSelection','undo','redoSelection','redo','undo']],
    ['unordered overlapping ranges',[edit([[2,'UV']],swapped,swapped)],[],['undoSelection','undo','redo','redoSelection']],
    ['two deferred edits',[edit([2,[1,'x']],sel(1)),{...edit([[1,'z'],1],sel(0)),mapped:[0,1,1,-1,2,0]}],
        [edit([1,[1,'\udc00','']],sel(2),sel(1))],['remote','redoSelection','redo','undo','undo','undo','redo']],
    ['empty changes are edits',[{...base(),changes:[2]}],[{...base(sel(2)),startSelection:sel(1)}],['undo','redoSelection','redoSelection']],
    ['mapped edit needs a saved selection',[edit([1,[1,'X']],null)],[],['remote']],
    ['no mapping below a selection-only entry',[edit([[1,'x'],1],sel(0)),base(sel(0))],[],['remote']],
    ['bare selection-only start has no inverse geometry',[{...base(),startSelection:sel(0)}],[],['undo']],
]) {
    const source=JSON.stringify({doc:'aβ',selection:sel(2),history:{done,undone}});
    let state=EditorState.fromJSON(JSON.parse(source),{extensions:[c.history(),EditorState.allowMultipleSelections.of(true)]},fields);
    const snap=()=>({wire:JSON.stringify(state.toJSON(fields)),queries:[c.undoDepth(state),c.redoDepth(state),c.canUndoSelection(state),c.canRedoSelection(state)]});
    const initial=snap(),steps=[];
    for(const op of ops) {
        let tr;
        try {
            const handled=op==='remote' ? !!(tr=state.update({changes:{from:0,insert:'!'},annotations:Transaction.addToHistory.of(false)}))
                : c[op]({state,dispatch:t=>tr=t});
            if(tr) state=tr.state;
            steps.push({op,handled,selectionSet:!!tr?.selection,...snap()});
        } catch(error) {steps.push({op,error:error.name}); break;}
    }
    output.push(JSON.stringify({name,source,initial,steps}));
}
globalThis.nativeSupport=output;
