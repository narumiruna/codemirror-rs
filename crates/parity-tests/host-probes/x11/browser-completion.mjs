import {basicSetup, EditorView} from 'codemirror';
import {autocompletion, completionStatus} from '@codemirror/autocomplete';
import {undoDepth} from '@codemirror/commands';
import {oneDark} from '@codemirror/theme-one-dark';
import {showTooltip} from '@codemirror/view';

let delayed = false, release;
function create() {
    const options = labels => labels.map(label => ({label}));
    const sources = [() => ({
        from:2,
        options:options(delayed ? ['alpha','alpine'] : ['alpha','alpine','amber','angle','apple','atom']),
        validFor:/^[a-z]*$/,
        commitCharacters:['.'],
    })];
    if (delayed) sources.push(() => new Promise(resolve => {
        release = () => resolve({from:2,options:options(['atom'])});
    }));
    return new EditorView({
        doc:'é a', selection:{anchor:3}, parent:document.body,
        extensions:[basicSetup, delayed ? [] : [oneDark, EditorView.theme({
            '.cm-tooltip.cm-tooltip-autocomplete > ul': {maxHeight:'96px'},
            '.cm-tooltip-autocomplete > ul > li': {height:'24px', boxSizing:'border-box'},
        })], autocompletion({
            interactionDelay:delayed ? 4000 : 0,
            activateOnTypingDelay:delayed ? 2500 : 100,
            override:sources,
        })],
    });
}
let view = create();
const events = [];
const paint = [];
const nativeInput = [];
function observeInput() {
    view.contentDOM.addEventListener('input', event => {
        if (event.isTrusted && event.inputType === 'insertText') nativeInput.push(event.data);
    });
}
observeInput();
function state() {
    view.observer.flush();
    view.measure();
    if (!view.hasFocus) throw Error('completion must retain editor focus');
    return completionStatus(view.state) ?? 'inactive';
}
function report(event,inserted = '') {
    if (inserted && nativeInput.pop() !== inserted) throw Error('expected trusted text insertion');
    const status = state();
    const doc = view.state.doc.toString();
    const byte = at => new TextEncoder().encode(doc.slice(0,at)).length;
    const {anchor,head} = view.state.selection.main;
    const options = [...view.dom.querySelectorAll('.cm-tooltip-autocomplete [role="option"]')].map(row => {
        const label = row.querySelector('.cm-completionLabel').textContent;
        return label + (row.getAttribute('aria-selected') === 'true' ? '*' : '');
    });
    const tooltip = view.state.facet(showTooltip).find(Boolean);
    const mode = delayed ? `pointer status=${status} popup=${popupState()} at=${tooltip ? byte(tooltip.pos) : '-'}` : `completion status=${status}`;
    events.push(`event=${event} text=${doc} anchor=${byte(anchor)} head=${byte(head)} undo=${undoDepth(view.state)}${inserted ? ` inserted=${inserted}` : ''} ${mode} options=[${options}]`);
}
function sample(label,index) {
    const popup = view.dom.querySelector('.cm-tooltip-autocomplete');
    const row = popup.querySelectorAll('[role="option"]')[index];
    const at = view.coordsAtPos(2,1);
    if (popup.getBoundingClientRect().top < at.bottom-1 || row.getBoundingClientRect().height <= 0) throw Error('expected rendered options below the query');
    if (label.startsWith('page-')) {
        const list = row.closest('ul').getBoundingClientRect(), box = row.getBoundingClientRect();
        if (Math.floor(popup.offsetHeight / row.offsetHeight) !== 4 ||
            row.getAttribute('aria-selected') !== 'true' || box.bottom > list.bottom + 1 || box.top < list.top - 1)
            throw Error('page key must reveal the selected option in a four-row popup');
    }
    let rgba = getComputedStyle(row).backgroundColor.match(/\d+/g).map(Number);
    if (rgba[3] === 0) rgba = getComputedStyle(popup).backgroundColor.match(/\d+/g).map(Number);
    paint.push(`paint=${label} value=#${rgba.slice(0,3).map(value => value.toString(16).padStart(2,'0')).join('')}`);
}
function popupState() {
    const popup = view.dom.querySelector('.cm-tooltip-autocomplete');
    return popup ? popup.classList.contains('cm-tooltip-autocomplete-disabled') ? 'stale' : 'live' : '-';
}
view.focus();
report('f3');
let finish;
const captured = new Promise(resolve => { finish = resolve; });
globalThis.completionOracle = {
    state, report, sample, finish, popupState,
    startPointer() {
        view.destroy();
        events.length = 0;
        paint.length = 0;
        delayed = true;
        view = create();
        observeInput();
        view.focus();
        report('f4');
    },
    release() { release(); },
    row(index) {
        const box = view.dom.querySelectorAll('.cm-tooltip-autocomplete [role="option"]')[index].getBoundingClientRect();
        return {x:box.left + box.width/2, y:box.top + box.height/2};
    },
};
await captured;
globalThis.nativeSupport = [...paint,...events];
view.destroy();
