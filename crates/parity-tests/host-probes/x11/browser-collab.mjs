import {collab, getClientID, getSyncedVersion, rebaseUpdates, receiveUpdates, sendableUpdates} from '@codemirror/collab';
import {history, historyKeymap, redoDepth, undoDepth} from '@codemirror/commands';
import {drawSelection, EditorView, keymap} from '@codemirror/view';
import {oneDark} from '@codemirror/theme-one-dark';
import {StateEffect, StateField} from '@codemirror/state';

const shareMark = StateEffect.define({map:(pos,changes)=>changes.mapPos(pos,1)});
const mark = StateField.define({create:()=>null, update(pos,tr) {
    return tr.effects.find(effect=>effect.is(shareMark))?.value ?? (pos == null ? null : tr.changes.mapPos(pos,1));
}});

const style = EditorView.theme({'&':{width:'320px',height:'76px'}});
const peers = ['A','B'].map(clientID => new EditorView({
    doc:'🦀',selection:{anchor:2},parent:document.body,
    extensions:[oneDark,style,drawSelection({cursorBlinkRate:0}),history(),keymap.of(historyKeymap),mark,collab({clientID,sharedEffects:tr=>tr.effects.filter(effect=>effect.is(shareMark))})],
}));
peers[0].focus();
const authority = [peers[0].state.doc];
const accepted = [], trace = [];
let stale;
const bytes = text => new TextEncoder().encode(text).length;
function draft(peer) {
    return [getSyncedVersion(peer.state),sendableUpdates(peer.state)];
}
function publish([base,updates]) {
    const rebased = rebaseUpdates(updates,accepted.slice(base));
    if (rebased.length !== 1) throw Error('Expected one submitted update');
    for (const update of rebased) {
        authority.push(update.changes.apply(authority.at(-1)));
        accepted.push(update);
    }
}
function receive(peer) {
    peer.dispatch(receiveUpdates(peer.state,accepted.slice(getSyncedVersion(peer.state))));
}
function inspect(peer) {
    const {state} = peer;
    const [version,updates] = draft(peer);
    let base = authority[version];
    const queue = updates.map(update => {
        const edits = [];
        update.changes.iterChanges((from,to,_newFrom,_newTo,insert) => {
            edits.push(`${bytes(base.sliceString(0,from))}..${bytes(base.sliceString(0,to))}:${insert}`);
        },true);
        base = update.changes.apply(base);
        const effect = update.effects?.filter(effect=>effect.is(shareMark))
            .map(effect=>`@${bytes(base.sliceString(0,effect.value))}`).join('') ?? '';
        return `${update.origin.startState.doc}>${edits.join('+')}${effect}`;
    });
    const visible = peer.contentDOM.querySelector('.cm-line').textContent;
    if (visible !== state.doc.toString()) throw Error('Rendered peer differs from its state');
    const head = bytes(state.sliceDoc(0,state.selection.main.head));
    const marker = state.field(mark);
    const byte = marker == null ? '-' : bytes(state.sliceDoc(0,marker));
    return `${getClientID(state)}=${visible}/${head}@${version}:${undoDepth(state)}:${redoDepth(state)}[${queue}]~${byte}`;
}
function report(event) {
    const focused = peers.filter(peer => peer.hasFocus);
    if (focused.length !== 1) throw Error('Expected one focused peer');
    trace.push(`collab=${event} authority=${authority.at(-1)}@${accepted.length} focused=${getClientID(focused[0].state)} ${peers.map(inspect).join(' ')}`);
}
document.addEventListener('keydown',event => {
    if (event.key === 'F2') {
        stale = draft(peers[1]);
        publish(draft(peers[0]));
        receive(peers[0]);
    } else if (event.key === 'F3') receive(peers[1]);
    else if (event.key === 'F4') {
        if (stale[0] >= accepted.length) throw Error('Expected stale base');
        publish(stale);
        peers.forEach(receive);
    } else if (event.key === 'F5') {
        publish(draft(peers.find(peer => peer.hasFocus)));
        peers.forEach(receive);
    } else if (event.key === 'F6') {
        peers[0].dispatch({effects:shareMark.of(peers[0].state.doc.length)});
    } else if (event.key === 'F7') {
        publish(draft(peers[0]));
        peers.forEach(receive);
    } else return;
    event.preventDefault();
});
globalThis.collabProbe = {
    report,
    point(index) {
        const {left,top,bottom} = peers[index].contentDOM.querySelector('.cm-line').getBoundingClientRect();
        return {x:left+180,y:(top+bottom)/2};
    },
    finish() {
        const bytes = new TextEncoder().encode(trace.join('\n')+'\n');
        document.getElementById('capture').textContent = btoa(String.fromCharCode(...bytes));
    },
};
