// Capture with capture_browser_fixture.mjs and lint_tooltip_actions_driver.mjs.
import {lintGutter, linter, setDiagnostics} from '@codemirror/lint';
import {Annotation} from '@codemirror/state';
import {EditorView, activateHover, closeHoverTooltips} from '@codemirror/view';

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8', {fatal: true});
const activation = Annotation.define();
const rows = [];
const realNow = Date.now;
let now = 0;
Date.now = () => 1000 + now;
let view, diagnostics, button, log, current;
const bytes = unit => encoder.encode(view.state.sliceDoc(0, unit)).length;
const units = byte => decoder.decode(encoder.encode(view.state.doc.toString()).slice(0, byte)).length;

function diagnostic(message, from, to, actions) {
    return {message, from: units(from), to: units(to), severity: 'warning', actions: actions.map(name => ({
        name,
        apply(view, from, to) {
            log.push(`${name}:${bytes(from)}..${bytes(to)}`);
            view.dispatch({annotations: activation.of(name)});
        },
    }))};
}

function publish(values) {
    view.dispatch(setDiagnostics(view.state, values));
}

function edit(from, to, insert) {
    view.dispatch({changes: {from: units(from), to: units(to), insert}});
}

function openBody(at) {
    activateHover(view, units(at), 1);
    view.measure();
}

const buttons = () => [...view.dom.querySelectorAll('.cm-tooltip-lint li')].map(row =>
    [...row.querySelectorAll('button.cm-diagnosticAction')]);

async function setup(name) {
    view?.destroy();
    const config = {hideOn: () => false};
    if (name === 'filtered') config.tooltipFilter = ([span, inner]) => [inner, {...span}];
    if (name === 'gutter-missing') config.markerFilter = ([, inner]) => [inner];
    if (name === 'gutter-copy') config.markerFilter = ([span, inner]) => [{...span}, inner];
    const gutter = name.startsWith('gutter');
    const extensions = [linter(null, config), EditorView.updateListener.of(update => {
        for (const tr of update.transactions) {
            const name = tr.annotation(activation);
            if (name) log.push(`dispatch:${name}`);
        }
    })];
    if (gutter) extensions.push(lintGutter({hoverTime: 0}));
    view = new EditorView({doc: name === 'late-point' ? '😀abcd tail' : '😀pre\nabcdefgh tail',
        parent: document.body, extensions});
    view.dom.style.marginTop = '80px';
    diagnostics = name === 'late-point'
        ? [diagnostic('span', 4, 8, ['Fix']), diagnostic('point', 6, 6, []), diagnostic('tail', 9, 13, [])]
        : [diagnostic('span', 8, 16, ['Fix', 'Ignore']), diagnostic('inner', 10, 13, ['Other'])];
    publish(diagnostics);
    if (gutter) {
        view.measure();
        view.dom.querySelector('.cm-lint-marker').dispatchEvent(new MouseEvent('mouseover', {bubbles: true}));
        await new Promise(resolve => setTimeout(resolve, 0));
    } else {
        openBody(name === 'late-point' ? 7 : 11);
    }
    if (!buttons()[0]?.[0]) throw Error(`Rendered action missing: ${name}`);
}

function prepare(name, step, event, at, row = 0, action = 0, retained = null) {
    current = [name, step, event, at, row, action];
    now = at;
    button = retained ?? buttons()[row][action];
    log = [];
    button.addEventListener(event, e => log.push(`${e.type}:${+e.isTrusted}:${+e.defaultPrevented}`),
        {once: true, capture: true});
    button.addEventListener(event, e => log.push(`end:${+e.defaultPrevented}`), {once: true});
}

function record() {
    if (log.length < 2) throw Error(`Action event did not reach its button: ${current}`);
    rows.push([...current, +view.dom.contains(button), log.join(',')].join('\t'));
}

function fire(name, step, event, at, row = 0, action = 0, retained = null) {
    prepare(name, step, event, at, row, action, retained);
    button.dispatchEvent(new MouseEvent(event, {bubbles: true, cancelable: true}));
    record();
}

globalThis.lintActions = {
    async start() {
        await setup('live');
        view.focus();
        const rect = buttons()[0][0].getBoundingClientRect();
        const x = (rect.left + rect.right) / 2, y = (rect.top + rect.bottom) / 2;
        if (document.elementFromPoint(x, y) !== buttons()[0][0]) throw Error('Action is not hittable');
        return {x, y};
    },
    prepare,
    record,
    async finish() {
        edit(0, 0, 'é');
        fire('live', 'independent button', 'click', 25, 0, 1);
        fire('live', 'before cutoff', 'click', 99);
        fire('live', 'at cutoff; mapped', 'click', 100);
        fire('live', 'press after click', 'mousedown', 101);
        fire('live', 'different row', 'click', 101, 1);
        fire('live', 'second cutoff', 'click', 200);
        view.dispatch({effects: closeHoverTooltips});
        openBody(13);
        fire('live', 'new button', 'click', 201);

        await setup('late-point');
        edit(6, 6, '🦀');
        fire('late-point', 'last matching marker in layer order', 'mousedown', 0);

        await setup('replacement');
        const old = buttons()[0][0];
        publish(diagnostics.map(d => ({...d})));
        fire('replacement', 'equal values with shared actions', 'mousedown', 0, 0, 0, old);
        publish(diagnostics);
        fire('replacement', 'restored identity still throttled', 'click', 99, 0, 0, old);
        fire('replacement', 'restored identity at cutoff', 'click', 100, 0, 0, old);

        await setup('filtered');
        fire('filtered', 'retained input reordered', 'click', 0);
        fire('filtered', 'clone with shared actions', 'click', 0, 1);

        await setup('gutter');
        const gutterOld = buttons()[0][0];
        edit(0, 0, 'é');
        fire('gutter', 'gutter uses live body range', 'mousedown', 0, 0, 0, gutterOld);
        fire('gutter', 'paired click', 'click', 20);
        fire('gutter', 'independent button', 'click', 25, 0, 1);
        publish(diagnostics.map(d => ({...d})));
        fire('gutter', 'same visible button after replacement', 'click', 100, 0, 0, gutterOld);

        await setup('gutter-missing');
        fire('gutter-missing', 'removed from body', 'mousedown', 0);
        fire('gutter-missing', 'retained by body', 'click', 0, 1);

        await setup('gutter-copy');
        fire('gutter-copy', 'equal body value with shared actions', 'mousedown', 0);
        fire('gutter-copy', 'retained by body', 'click', 0, 1);

        view.destroy();
        Date.now = realNow;
        globalThis.nativeSupport = rows;
        finish();
    },
};
let finish;
await new Promise(resolve => finish = resolve);
