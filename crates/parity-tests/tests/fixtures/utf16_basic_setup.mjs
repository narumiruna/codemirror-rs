// Capture with capture_browser_fixture.mjs using codemirror,@codemirror/lang-json
// and capture_static_browser_driver.mjs. Pins are in docs/codemirror-upstream.json.
import {EditorSelection, EditorState, Prec, Text} from '@codemirror/state';
import {tags} from '@lezer/highlight';

Object.defineProperty(navigator, 'platform', {value: 'Linux x86_64'});
const {basicSetup, EditorView} = await import('codemirror');
const {drawSelection, getDrawSelectionConfig, lineNumbers, runScopeHandlers} = await import('@codemirror/view');
const {redoDepth, undoDepth} = await import('@codemirror/commands');
const {bracketMatching, foldedRanges, highlightingFor} = await import('@codemirror/language');
const {highlightSelectionMatches} = await import('@codemirror/search');
const {json} = await import('@codemirror/lang-json');

const rows = [];
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));
const selection = state => state.selection.toJSON();
const columns = view => [...view.dom.querySelectorAll('.cm-gutter')];
function layout(view, name) {
    view.measure();
    const {state} = view;
    const marks = selector => [...view.contentDOM.querySelectorAll(selector)];
    const bounds = span => {
        const from = view.posAtDOM(span);
        return [from, from + span.textContent.length];
    };
    const folds = [];
    foldedRanges(state).between(0, state.doc.length, (from, to) => { folds.push([from, to]); });
    const gutters = columns(view);
    if (gutters.length !== 2 || !gutters[0].classList.contains('cm-lineNumbers') ||
        !gutters[1].classList.contains('cm-foldGutter')) throw Error('unexpected gutter order');
    const [numberSpacer, ...numbers] = gutters[0].children;
    const [foldSpacer, ...foldRows] = gutters[1].children;
    rows.push({name, selection: selection(state), folds,
        numbers: {spacer: numberSpacer.textContent,
            rows: numbers.map(line => [line.textContent, line.classList.contains('cm-activeLineGutter')])},
        fold: {spacer: foldSpacer.textContent, rows: foldRows.filter(line => line.firstElementChild)
            .map(line => [line.textContent, line.firstElementChild.title])},
        active: marks('.cm-activeLine').map(line => view.posAtDOM(line)),
        matches: marks('.cm-selectionMatch').map(span => [...bounds(span), span.classList.contains('cm-selectionMatch-main')]),
        brackets: marks('.cm-matchingBracket').map(bounds),
        draw: getDrawSelectionConfig(state), fallback: highlightingFor(state, [tags.keyword]) != null,
        layers: ['cm-cursorLayer', 'cm-selectionLayer'].filter(name => view.dom.querySelector('.' + name)),
    });
}
function clickFold(view) {
    const marker = view.dom.querySelector('.cm-foldGutter > .cm-gutterElement:not(:first-child) span');
    if (!marker) throw Error('fold marker missing');
    const rect = marker.getBoundingClientRect();
    marker.dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true,
        clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2}));
}
{
    const doc = Text.of(['{', '  "key": "😀\ud800\u200b",', '  "other": "key"', '}']);
    const head = doc.line(3).from + 13;
    const view = new EditorView({doc, parent: document.body,
        selection: EditorSelection.create([EditorSelection.cursor(1), EditorSelection.cursor(head)], 1),
        extensions: [Prec.low(basicSetup), json(), basicSetup, EditorState.allowMultipleSelections.of(false),
            Prec.low([lineNumbers({formatNumber: n => `#${n}`}), drawSelection({cursorBlinkRate: 700, drawRangeCursor: true}),
                bracketMatching({afterCursor: false}), highlightSelectionMatches({highlightWordAroundCursor: true})])],
    });
    try {
        layout(view, 'multiple');
        rows.at(-1).specials = [...view.contentDOM.querySelectorAll('.cm-specialChar')].map(mark => mark.title);
        view.dispatch({selection: {anchor: head}});
        layout(view, 'selection-matches');
        view.dispatch({selection: {anchor: 0}});
        layout(view, 'before-bracket');
        clickFold(view);
        layout(view, 'fold');
        clickFold(view);
        layout(view, 'unfold');
    } finally {
        view.destroy();
    }
}

for (const [name, doc, ranges, extensions, key] of [
    ['pair', Text.of(['\ud800😀', '', '\udc00', '']), [4, 7], [], '['],
    ['indent', Text.of(['[', '  "\ud800😀"', '      ']), null, json(), ']'],
]) {
    const heads = ranges ?? [doc.length];
    const view = new EditorView({doc, parent: document.body, extensions: [basicSetup, basicSetup, extensions],
        selection: EditorSelection.create(heads.map(head => EditorSelection.cursor(head))),
    });
    const steps = [];
    const snapshot = () => {
        const {state} = view;
        steps.push({lines: state.doc.toJSON().map(units), selection: selection(state),
            history: [undoDepth(state), redoDepth(state)]});
    };
    try {
        snapshot();
        view.focus();
        if (!document.execCommand('insertText', false, key)) throw Error(`no browser edit: ${name}`);
        view.observer.flush();
        snapshot();
        const event = new InputEvent('beforeinput', {inputType: 'historyUndo', bubbles: true, cancelable: true});
        view.contentDOM.dispatchEvent(event);
        snapshot();
        const redo = new KeyboardEvent('keydown', {key: 'y', ctrlKey: true, cancelable: true});
        const handled = runScopeHandlers(view, redo, 'editor');
        snapshot();
        rows.push({name, steps, prevented: event.defaultPrevented, handled});
    } finally {
        view.destroy();
    }
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
