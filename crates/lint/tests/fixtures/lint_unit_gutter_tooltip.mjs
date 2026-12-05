// Use crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs with local pins.
import {lintGutter, linter, setDiagnostics, setDiagnosticsEffect} from '@codemirror/lint';
import {Annotation, Compartment, EditorState, Text} from '@codemirror/state';
import {EditorView, showTooltip} from '@codemirror/view';

const gutter = new Compartment(), policy = new Compartment();
const tag = Annotation.define();
const events = [], hides = [], rows = [];
const configure = initial => lintGutter(initial ? {
    tooltipFilter: list => list.includes(span) ? [inner, {...span}, span, cross] : [],
} : {hoverTime: 45, tooltipFilter: list => list.toReversed()});
const hide = (label, decision) => linter(null, {hideOn(tr, from, to) {
    hides.push(`${label}:${from}..${to}`);
    return decision;
}});
const view = new EditorView({parent: document.body, state: EditorState.create({
    doc: Text.of(['😀pre', 'b\r\n\ud800ad', 'tail']),
    extensions: [EditorState.lineSeparator.of('||'), gutter.of(configure(true)),
        policy.of([]), linter(null, {markerFilter: list => list.filter(d => d.message !== 'hidden')}),
        EditorView.updateListener.of(update => {
            for (const tr of update.transactions) if (tr.annotation(tag)) {
                const {anchor, head} = tr.state.selection.main;
                events.push(`${tr.annotation(tag)}:${anchor}..${head}:${+tr.scrollIntoView}`);
            }
        })],
})});
const diag = (message, from, to, severity) => ({message, from, to, severity, actions: [{
    name: 'Reveal', apply(view, from, to) {
        view.dispatch({selection: {anchor: from, head: to}, scrollIntoView: true, annotations: tag.of(message)});
    },
}]});
const span = diag('span', 6, 12, 'warning'), inner = diag('inner', 9, 11, 'info');
const hidden = diag('hidden', 10, 11, 'error'), cross = diag('cross', 13, 17, 'info');
const initial = [span, inner, hidden, cross];
const publish = (rows = initial) => view.dispatch(setDiagnostics(view.state, rows));
const edit = (from, insert, effects) => view.dispatch({changes: {from, insert}, effects});
const buttons = () => [...view.dom.querySelectorAll('.cm-tooltip-lint button')];
const leave = () => window.dispatchEvent(new MouseEvent('mousemove', {clientX: -100, clientY: -100}));
const active = () => view.state.facet(showTooltip).find(Boolean);
let delay;
function hover(index = 0) {
    view.measure();
    const marker = view.dom.querySelectorAll('.cm-gutter-lint .cm-lint-marker')[index];
    if (!marker) throw Error(`missing marker ${index}`);
    if (!marker.onmouseover) return;
    const set = window.setTimeout;
    let dwell;
    try {
        window.setTimeout = (callback, ms) => { dwell = callback; delay = ms; return 1; };
        marker.dispatchEvent(new MouseEvent('mouseover', {bubbles: true}));
    } finally {
        window.setTimeout = set;
    }
    dwell();
}
const realNow = Date.now;
let time = 0;
Date.now = () => 1000 + time;
function fire(button, at, type = 'click') {
    time = at;
    const event = new MouseEvent(type, {bubbles: true, cancelable: true});
    button.dispatchEvent(event);
    if (!event.defaultPrevented) throw Error('button did not prevent default');
}
function step(name, change) {
    delay = null;
    change();
    view.measure();
    const tip = active();
    const messages = [...view.dom.querySelectorAll('.cm-tooltip-lint .cm-diagnosticText')].map(x => x.textContent);
    if (Boolean(tip) !== Boolean(messages.length)) throw Error(`missing tooltip DOM: ${name}`);
    rows.push([name, delay ?? '-', tip?.pos ?? '-', messages.join(',') || '-',
        events.splice(0).join(',') || '-', hides.splice(0).join(',') || '-'].join('\t'));
}
try {
    step('publish', publish);
    if (!view.dom.querySelector('.cm-lint-marker-error')) throw Error('tooltip changed marker severity');
    step('configure', () => view.dispatch({effects: gutter.reconfigure(configure(false))}));
    step('prefix before pointer entry', () => edit(0, 'Z'));
    step('retained empty capture', () => hover(1));
    step('open retained capture', () => hover());
    const [bInner, bCopy, bSpan, bCross] = buttons();
    step('retained', () => fire(bInner, 0, 'mousedown'));
    step('copy', () => fire(bCopy, 0));
    step('original', () => fire(bSpan, 0));
    step('paired', () => fire(bSpan, 99));
    step('other line', () => fire(bCross, 99));
    step('edit outside anchor line', () => edit(0, '\udc00'));
    step('mapped', () => fire(bSpan, 100));
    const moved = initial.map(d => ({...d, from: d.from + 2, to: d.to + 2}));
    step('replace', () => publish(moved));
    step('stale', () => fire(bSpan, 200));
    step('restore identity', () => publish(initial));
    step('stale event still throttles', () => fire(bSpan, 299));
    step('restored action', () => fire(bSpan, 300));
    step('edit after literal LF on anchor line', () => edit(12, 'X'));
    step('explicit close', () => { hover(1); leave(); });
    step('open rebuilt marker', () => hover(1));
    step('body-filtered action', () => fire(buttons()[1], 301));
    step('configure only', () => view.dispatch({effects: policy.reconfigure(hide('keep', false))}));
    step('keep at anchor insertion', () => edit(active().pos, 'Y'));
    step('selection only', () => view.dispatch({selection: {anchor: 0}}));
    step('publication only', () => publish([]));
    step('keep beats edit with publication', () => edit(0, 'W', setDiagnosticsEffect.of([])));
    step('new policy in edit result', () => edit(0, 'Q', policy.reconfigure(hide('hide', true))));

    // Reopen with a default policy and show that a same-transaction publication
    // hides the tooltip even though the document edit is outside its old line.
    step('reset', () => view.dispatch({effects: [policy.reconfigure([]), setDiagnosticsEffect.of(moved)]}));
    step('reopen for joined update', () => hover(1));
    if (view.state.doc.lineAt(active().pos).from === 0) throw Error('expected an unrelated edit');
    step('edit and publish', () => edit(0, 'R', setDiagnosticsEffect.of([])));
} finally {
    Date.now = realNow;
    view.destroy();
}
globalThis.nativeSupport = rows;
