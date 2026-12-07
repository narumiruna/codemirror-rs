import {basicSetup, EditorView} from 'codemirror';
import {autocompletion, completionStatus, currentCompletions, pickedCompletion,
    selectedCompletion, selectedCompletionIndex, startCompletion} from '@codemirror/autocomplete';
import {placeholder} from '@codemirror/view';
import {search} from '@codemirror/search';
import {oneDark} from '@codemirror/theme-one-dark';

const doc = '🦀éb céd';
let view = new EditorView({
    doc, selection: {anchor: 2, head: 3}, parent: document.body,
    extensions: [basicSetup, oneDark, search({top:true}), placeholder('Type code'),
        EditorView.contentAttributes.of({'aria-label':'Editor'})],
});
const picked = [];
const scalar = (text, end) => Array.from(text.slice(0,end)).length;
const selection = (text, from, to) => `${scalar(text,from)}..${scalar(text,to)}`;
view.focus();
globalThis.a11yOracle = {
    async completion() {
        view.destroy();
        view = new EditorView({
            doc: 'é a', selection: {anchor: 3}, parent: document.body,
            extensions: [basicSetup, EditorView.contentAttributes.of({'aria-label':'Editor'}),
                EditorView.updateListener.of(update => {
                    for (const tr of update.transactions) {
                        const choice = tr.annotation(pickedCompletion);
                        if (choice) picked.push(choice.label);
                    }
                }),
                autocompletion({interactionDelay: 0, activateOnTyping: false, override: [() => ({
                    from: 2, options: [{label: 'alpha'}, {label: 'alpine'}], filter: false,
                    validFor: () => true, commitCharacters: ['e', 'é'],
                })]})],
        });
        view.focus();
        startCompletion(view);
        for (let i = 0; i < 50 && !view.dom.querySelector('[role=listbox]'); i++)
            await new Promise(resolve => setTimeout(resolve, 10));
    },
    completionState() {
        view.observer.flush();
        const {state} = view;
        return {composing: view.composing, status: completionStatus(state),
            options: currentCompletions(state).map(item => item.label),
            selected: selectedCompletion(state)?.label, index: selectedCompletionIndex(state), picked};
    },
    select() {
        const start = view.domAtPos(6), end = view.domAtPos(7);
        document.getSelection().setBaseAndExtent(start.node,start.offset,end.node,end.offset);
        view.observer.flush();
    },
    observe() {
        view.observer.flush();
        view.measure();
        const {from,to} = view.state.selection.main;
        const field = view.dom.querySelector('input[name="search"]');
        return {
            Editor: {text:view.state.doc.toString(), selection:selection(doc,from,to), placeholder:view.contentDOM.getAttribute('aria-placeholder')},
            Find: field ? {text:field.value, selection:selection(field.value,field.selectionStart,field.selectionEnd), placeholder:field.placeholder} : null,
        };
    },
};
let finish;
const capture = new Promise(resolve => { finish = resolve; });
a11yOracle.finish = finish;
globalThis.nativeSupport = await capture;
view.destroy();
