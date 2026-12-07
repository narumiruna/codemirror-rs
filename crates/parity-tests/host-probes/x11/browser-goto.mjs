import {EditorView, keymap} from '@codemirror/view';
import {searchKeymap} from '@codemirror/search';

const view = new EditorView({
    doc: Array.from({length:50}, (_,i) => '🦀row ' + (i+1)).join('\n'),
    extensions:[keymap.of(searchKeymap),EditorView.theme({
        '.cm-scroller':{height:'120px',overflowY:'scroll',lineHeight:'24px'},
        '.cm-content':{padding:'0'},
    })],parent:document.body,
});
view.focus();
globalThis.nativeSupport = [];
globalThis.gotoProbe = {
    async report(event) {
        for(let i=0;i<4;i++) await new Promise(requestAnimationFrame);
        const field=view.dom.querySelector('.cm-goto-line input');
        const {head}=view.state.selection.main, line=view.state.doc.lineAt(head);
        const box=view.scrollDOM.getBoundingClientRect();
        const visible=y=>view.state.doc.lineAt(view.posAtCoords({x:box.left+10,y})).number;
        const focus=document.activeElement===field?'field':view.hasFocus?'editor':'other';
        nativeSupport.push(`goto=${event} focus=${focus} input=${field?.value??'-'} range=${field?field.selectionStart+'..'+field.selectionEnd:'-'} line=${line.number} col=${head-line.from} visible=${visible(box.top+1)}..${visible(box.bottom-1)}`);
    },
    finish() {document.querySelector('#capture').textContent=btoa(nativeSupport.join('\n')+'\n');},
};
