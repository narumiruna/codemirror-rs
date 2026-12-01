// Replay through capture_browser_fixture.mjs with @codemirror/view.
import {Compartment} from '@codemirror/state';
import {EditorView, panels, showPanel} from '@codemirror/view';

const rows = [];
const makePanel = (top, size) => () => {
    const dom = document.createElement('div');
    dom.style.height = `${size}px`;
    return {dom, top};
};
const top1 = makePanel(true, 12), top2 = makePanel(true, 8), bottom = makePanel(false, 16);
for (const [name, outside, steps] of [
    ['built-in', [], [[top1, top2, bottom], [top2, bottom], [bottom], []]],
    ['outside-top', ['top'], [[top1, bottom]]],
    ['outside-bottom', ['bottom'], [[top1, bottom]]],
    ['outside-both', ['top', 'bottom'], [[top1, bottom]]],
]) {
    const containers = {};
    for (const side of outside) {
        containers[`${side}Container`] = document.body.appendChild(document.createElement('section'));
    }
    const config = new Compartment();
    const view = new EditorView({doc: 'first\nsecond\nthird', parent: document.body, extensions: [
        panels(containers), config.of([]), EditorView.theme({'.cm-scroller': {height: '100px'}}),
    ]});
    for (const [step, active] of steps.entries()) {
        view.dispatch({effects: config.reconfigure(active.map(make => showPanel.of(make)))});
        view.measure();
        const base = view.dom.getBoundingClientRect();
        const bounds = (side) => {
            const parent = containers[`${side}Container`] ?? view.dom;
            const rect = parent.querySelector(`.cm-panels-${side}`)?.getBoundingClientRect();
            return rect ? [rect.left - base.left, rect.top - base.top, rect.right - base.left, rect.bottom - base.top] : null;
        };
        const covered = view.state.facet(EditorView.coveredMargins).map(provide => provide(view)).filter(Boolean);
        if (covered.length > 1) throw new Error('Multiple panel margin providers');
        const edges = covered.length ? [
            covered[0].top == null ? null : covered[0].top - base.top,
            covered[0].bottom == null ? null : covered[0].bottom - base.top,
        ] : null;
        rows.push({name, step, outside, top: bounds('top'), bottom: bounds('bottom'), edges});
    }
    view.destroy();
    for (const container of Object.values(containers)) container.remove();
}
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
