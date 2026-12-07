import {Compartment, EditorState} from '@codemirror/state';
import {EditorView, keymap} from '@codemirror/view';
import {deleteCharBackward} from '@codemirror/commands';
import {lintKeymap, openLintPanel, setDiagnostics} from '@codemirror/lint';

const language = new Compartment();
const phrases = (list, close, empty) => EditorState.phrases.of({Diagnostics:list, close, 'No diagnostics':empty});
const view = new EditorView({doc:'a'.repeat(32), parent:document.body, extensions:[
    language.of(phrases('Erreurs', 'Fermer', 'Aucun diagnostic')),
    keymap.of([...lintKeymap, {key:'Backspace', run:deleteCharBackward}]),
    EditorView.theme({'.cm-panel-lint ul':{height:'60px'}, '.cm-panel-lint li':{height:'20px', boxSizing:'border-box', padding:0},
        '.cm-panel-lint li:has(.tall)':{height:'100px'}}),
]});
const rows = Array.from({length:12}, (_, i) => ({from:2*i, to:2*i+1, severity:'info', message:'fallback', renderMessage(view) {
    const span = document.createElement('span');
    span.textContent = `D${i}/${view.state.doc.length}`;
    if (i === 10) span.className = 'tall';
    return span;
}}));
openLintPanel(view);
globalThis.scrollProbe = {
    open() { openLintPanel(view); },
    publish() { view.dispatch(setDiagnostics(view.state, rows)); },
    insert() { view.dispatch({changes:{from:0,insert:'😀'}}); },
    translate() { view.dispatch({effects:language.reconfigure(phrases('Diagnóstico', 'Cerrar', 'Sin diagnósticos'))}); },
    clear() { view.dispatch(setDiagnostics(view.state, [])); },
    async measure() {
        await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        const list = view.dom.querySelector('[role=listbox]');
        const row = list.querySelector('[aria-selected=true]');
        const {top} = list.getBoundingClientRect();
        const rect = row?.getBoundingClientRect();
        const {anchor,head} = view.state.selection.main;
        return {scroll:list.scrollTop, band:rect ? [Math.max(0,rect.top-top), Math.min(list.clientHeight,rect.bottom-top)] : [],
            selection:[anchor,head], owner:document.activeElement === list ? 'list' : view.hasFocus ? 'editor' : 'other'};
    },
};
globalThis.nativeSupport = await new Promise(resolve => scrollProbe.finish = resolve);
view.destroy();
