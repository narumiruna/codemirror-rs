import {basicSetup} from 'codemirror';
import {undoDepth} from '@codemirror/commands';
import {markdown} from '@codemirror/lang-markdown';
import {syntaxHighlighting} from '@codemirror/language';
import {getSearchQuery, search} from '@codemirror/search';
import {Compartment} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';
import {oneDark, oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';

const appearance = new Compartment();
let view = new EditorView({
    doc: 'aéb', selection: {anchor: 3}, parent: document.body,
    extensions: [basicSetup, appearance.of(oneDark), showTooltip.of({pos: 0, create() {
        return {dom: document.createElement('div')};
    }})],
});
const observations = [];
const events = [];
function rgbHex(value) {
    const [r, g, b] = value.match(/\d+/g).map(Number);
    return `#${[r, g, b].map(unit => unit.toString(16).padStart(2, '0')).join('')}`;
}
function color(label, value) {
    observations.push(`paint=${label} value=${rgbHex(value)}`);
}
function byte(text, offset) {
    return new TextEncoder().encode(text.slice(0, offset)).length;
}
function report(event, status = '') {
    const doc = view.state.doc.toString();
    const {anchor, head} = view.state.selection.main;
    events.push(`event=${event} text=${doc} anchor=${byte(doc, anchor)} head=${byte(doc, head)} undo=${undoDepth(view.state)}${status}`);
}
function key(label, options = {}, target = view.contentDOM) {
    target.dispatchEvent(new KeyboardEvent('keydown', {
        key: label, bubbles: true, cancelable: true, ...options,
    }));
    view.measure();
}
function tooltip() {
    return getComputedStyle(view.dom.querySelector('.cm-tooltip'));
}
function clipboard(type, value) {
    const data = new DataTransfer();
    if (value !== undefined) data.setData('text/plain', value);
    const accepted = !view.contentDOM.dispatchEvent(new ClipboardEvent(type, {
        clipboardData: data, bubbles: true, cancelable: true,
    }));
    if (!accepted) throw Error(`expected ${type} handler`);
    view.measure();
    if (type !== 'paste') observations.push(`clipboard=${type} value=${data.getData('text/plain')}`);
}
function findField() {
    return view.dom.querySelector('.cm-search input[name="search"]');
}
function findReport(event) {
    const field = findField();
    const panel = field ? 'open' : 'closed';
    const focus = field && document.activeElement === field ? 'panel' : view.hasFocus ? 'editor' : 'other';
    const selection = field ? `${byte(field.value, field.selectionStart)}..${byte(field.value, field.selectionEnd)}` : '-';
    const doc = view.state.doc.toString();
    const marks = [...view.contentDOM.querySelectorAll('.cm-searchMatch')].map(mark => {
        const from = view.posAtDOM(mark, 0);
        const to = from + mark.textContent.length;
        return `${byte(doc, from)}..${byte(doc, to)}${mark.classList.contains('cm-searchMatch-selected') ? '*' : ''}`;
    });
    report(event, ` panel=${panel} focus=${focus} query=${getSearchQuery(view.state).search} field=${selection} marks=[${marks}]`);
}
function findOutline(name) {
    const mark = view.contentDOM.querySelector('.cm-searchMatch');
    color(name, mark ? getComputedStyle(mark).outlineColor : getComputedStyle(view.dom).backgroundColor);
}
function editFind(operation, inputType, label, text) {
    const field = findField();
    let trusted = false;
    field.addEventListener('input', event => {
        trusted = event.isTrusted && event.inputType === inputType;
    }, {once: true});
    if (!document.execCommand(operation, false, text) || !trusted) throw Error('expected trusted Find input');
    field.dispatchEvent(new KeyboardEvent('keyup', {key: label, bubbles: true}));
    view.measure();
    findReport(label.toLowerCase());
}
function highlightReport(phase) {
    const doc = view.state.doc.toString();
    const line = view.contentDOM.querySelector('.cm-line');
    if (line.textContent !== doc) throw Error('expected one rendered Markdown line');
    const walker = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    let node = walker.nextNode(), from = 0;
    for (const token of ['Head', 'Bold', 'Italic', 'Link']) {
        const at = doc.indexOf(token);
        while (node && at >= from + node.length) {
            from += node.length;
            node = walker.nextNode();
        }
        const style = getComputedStyle(node.parentElement);
        const color = rgbHex(style.color);
        if (token === 'Head') observations.push(`glyph=${phase} value=${color}`);
        if (token === 'Link') observations.push(`raster=${phase}/Link underline=${style.textDecorationLine.includes('underline')}`);
        events.push(`style=${phase}/${token} color=${color} weight=${style.fontWeight} italic=${style.fontStyle === 'italic'} decoration=${style.textDecorationLine}`);
    }
}
try {
    view.focus();
    view.measure();
    color('dark-root', getComputedStyle(view.dom).backgroundColor);
    color('dark-tooltip', tooltip().backgroundColor);
    view.dispatch({effects: appearance.reconfigure(EditorView.theme({
        '&': {backgroundColor: 'white'},
        '.cm-tooltip': {borderTopColor: '#8b542e', borderBottomColor: '#104080'},
    }))});
    view.measure();
    report('f2');
    color('light-root', getComputedStyle(view.dom).backgroundColor);
    color('light-tooltip-top', tooltip().borderTopColor);
    color('light-tooltip-bottom', tooltip().borderBottomColor);

    const hit = view.coordsAtPos(2, 1);
    const x = hit.left - 1;
    const y = (hit.top + hit.bottom) / 2;
    const target = document.elementFromPoint(x, y);
    target.dispatchEvent(new MouseEvent('mousedown', {
        clientX: x, clientY: y, button: 0, buttons: 1, detail: 1,
        bubbles: true, cancelable: true,
    }));
    target.dispatchEvent(new MouseEvent('mouseup', {clientX: x, clientY: y, bubbles: true}));
    view.measure();
    report('mouse');
    key('ArrowLeft', {shiftKey: true});
    report('left');
    color('drawn-selection', getComputedStyle(view.dom.querySelector('.cm-selectionBackground')).backgroundColor);
    key('Backspace');
    report('backspace');
    key('z', {ctrlKey: true});
    report('z');

    view.destroy();
    view = new EditorView({
        doc: 'aéb céd', selection: {anchor: 1}, parent: document.body,
        extensions: [basicSetup, EditorView.lineWrapping, EditorView.theme({
            '&': {width: '46px'},
            '.cm-gutters': {display: 'none'},
            '.cm-content': {padding: '0'},
            '.cm-line': {padding: '0'},
            '.cm-scroller': {fontFamily: '"DejaVu Sans Mono", monospace', fontSize: '18px', lineHeight: '28px'},
        })],
    });
    view.focus();
    view.measure();
    if (view.coordsAtPos(1, 1).top >= view.coordsAtPos(5, 1).top) throw Error('expected measured wrap');
    report('f3');
    key('ArrowDown');
    report('down');
    key('ArrowUp');
    report('up');
    key('ArrowDown');
    report('down');
    key('Home', {shiftKey: true});
    report('home');
    color('wrapped-selection', getComputedStyle(view.dom.querySelector('.cm-selectionBackground')).backgroundColor);

    view.destroy();
    view = new EditorView({
        doc: 'aéb', selection: {anchor: 1, head: 2}, parent: document.body,
        extensions: [basicSetup,
            EditorView.clipboardOutputFilter.of(text => `copy:${text}`),
            EditorView.clipboardInputFilter.of(text => `paste:${text}`),
        ],
    });
    view.focus();
    view.measure();
    report('f4');
    clipboard('copy');
    report('c');
    clipboard('cut');
    report('x');
    clipboard('paste', '猫');
    report('v');
    key('z', {ctrlKey: true});
    report('z');
    key('z', {ctrlKey: true});
    report('z');

    view.destroy();
    view = new EditorView({
        doc: 'aéb céd', selection: {anchor: 1, head: 2}, parent: document.body,
        extensions: [basicSetup, search({top: true}), oneDark],
    });
    view.focus();
    view.measure();
    findReport('f5');
    key('f', {ctrlKey: true});
    findReport('f');
    const panel = getComputedStyle(view.dom.querySelector('.cm-panels-top'));
    color('search-panel', panel.backgroundColor);
    color('search-panel-edge', panel.borderBottomColor);
    color('search-field-edge', getComputedStyle(findField()).borderTopColor);
    findOutline('search-seeded-outline');
    key('g', {ctrlKey: true}, findField());
    findReport('g');
    editFind('insertText', 'insertText', 'b', 'b');
    findOutline('search-edited-outline');
    key('Enter', {keyCode: 13}, findField());
    findReport('enter');
    editFind('delete', 'deleteContentBackward', 'Backspace');
    findOutline('search-reset-background');
    key('Escape', {}, findField());
    findReport('escape');

    view.destroy();
    view = new EditorView({doc: 'aé ', selection: {anchor: 3}, parent: document.body, extensions: [basicSetup]});
    view.focus();
    view.measure();
    report('f6');
    const wallTime = Date.now;
    let time = wallTime();
    try {
        Date.now = () => time;
        for (const text of ['(', 'x', ')']) {
            time += 1000;
            let trusted = false;
            view.contentDOM.addEventListener('input', event => {
                trusted = event.isTrusted && event.inputType === 'insertText';
            }, {once: true});
            // Make the browser perform the edit instead of dispatching a mock input event.
            if (!document.execCommand('insertText', false, text) || !trusted) throw Error('expected trusted text input');
            view.observer.flush();
            view.measure();
            report('type', ` inserted=${text}`);
        }
        for (let i = 0; i < 3; i++) {
            key('z', {ctrlKey: true});
            report('z');
        }
    } finally {
        Date.now = wallTime;
    }

    view.destroy();
    const source = '# Head **Bold** *Italic* [Link](https://example.invalid)';
    const theme = new Compartment();
    view = new EditorView({
        doc: source, selection: {anchor: source.length}, parent: document.body,
        extensions: [markdown(), theme.of([])],
    });
    for (const [phase, extension] of [
        ['f7', []], ['f8', oneDarkTheme], ['f9', syntaxHighlighting(oneDarkHighlightStyle)], ['f10', oneDark], ['f11', []],
    ]) {
        view.dispatch({effects: theme.reconfigure(extension)});
        view.measure();
        report(phase);
        highlightReport(phase);
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = [...observations, ...events];
