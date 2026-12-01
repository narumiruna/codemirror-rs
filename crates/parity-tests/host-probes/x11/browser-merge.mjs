import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';

let filtered = 0;
const filter = EditorState.transactionFilter.of(tr => {
    if (tr.isUserEvent('revert')) {
        tr.changes.mapPos(tr.startState.doc.length);
        try {
            tr.changes.mapPos(tr.startState.doc.length + 1);
            throw Error('Accepted a position past EOF');
        } catch (error) {
            if (!(error instanceof RangeError)) throw error;
        }
        filtered++;
    }
    return tr;
});

const shared = 'common one\ncommon two\ncommon three\ncommon four\ncommon five\ncommon six\ncommon seven\ncommon eight';
const merge = new MergeView({
    a: {extensions:filter,doc:`header\nold é\n${shared}\nold tail\nfinal`},
    b: {extensions:filter,doc:`header\nnew 猫\nadded\n${shared}\nnew tail\nfinal`},
    parent:document.body,
    collapseUnchanged:{margin:1,minSize:2},
    revertControls:'a-to-b',
});
const traces = [];
function marker(side) {
    return merge[side].dom.querySelector('.cm-changedLineGutter');
}
function commonTop(side) {
    const view = merge[side];
    const line = Array.from(view.contentDOM.children).find(node => node.textContent === 'common one');
    if (!line) throw Error('Missing visible shared line');
    return line.getBoundingClientRect().top;
}
function buttons() {
    return Array.from(merge.dom.querySelectorAll('.cm-merge-revert button'));
}
function piece(side) {
    return Array.from(merge[side].contentDOM.children)
        .filter(el => el.matches('.cm-line, .cm-collapsedLines')).map(el => el.textContent).join('|');
}
function report(name) {
    const arrows = buttons().map((button,index) => {
        if (button.ariaLabel !== 'Revert this chunk') throw Error('Missing revert label');
        if (Math.abs(parseFloat(button.style.top) - merge.a.lineBlockAt(merge.chunks[index].fromA).top)>0.01) {
            throw Error('Control not aligned to A');
        }
        return button.textContent;
    }).join('');
    const order = merge.a.dom.getBoundingClientRect().left < merge.b.dom.getBoundingClientRect().left ? 'AB' : 'BA';
    const synced = Math.abs(commonTop('a')-commonTop('b')) < 1;
    traces.push(`merge=${name} order=${order} chunks=${merge.chunks.length} arrows=${arrows} synced=${synced} A=[${piece('a')}] B=[${piece('b')}]`);
}
function point(el) {
    const {left,top,width,height} = el.getBoundingClientRect();
    if (!width || !height) throw Error('Missing click target');
    return {x:left+width/2,y:top+height/2};
}
document.addEventListener('keydown', event => {
    if (event.key === 'F2') {
        merge.reconfigure({orientation:'b-a'});
    } else if (event.key === 'F3') {
        merge.reconfigure({revertControls:'b-to-a'});
    } else return;
    event.preventDefault();
});
globalThis.mergeOracle = {
    async settle() { for (let i=0; i<3; i++) await new Promise(resolve=>requestAnimationFrame(resolve)); },
    report,
    collapse(side) { return point(merge[side].dom.querySelector('.cm-collapsedLines')); },
    revert(index) { return point(buttons()[index]); },
    sample() {
        for (const side of ['a','b']) {
            const color = getComputedStyle(marker(side)).backgroundColor.match(/\d+/g).slice(0,3)
                .map(value=>Number(value).toString(16).padStart(2,'0')).join('');
            traces.push(`paint=merge-${side} value=#${color}`);
        }
    },
    finish() {
        if (filtered !== 2) throw Error(`Expected two filtered revert proposals, got ${filtered}`);
        const bytes = new TextEncoder().encode(traces.join('\n') + '\n');
        document.getElementById('capture').textContent = btoa(String.fromCharCode(...bytes));
    },
};
