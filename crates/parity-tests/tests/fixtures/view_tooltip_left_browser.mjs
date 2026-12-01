// Run with capture_browser_fixture.mjs, headless Chromium, and the pinned @codemirror/view archives.
import {Compartment} from '@codemirror/state';
import {EditorView, repositionTooltips, showTooltip, tooltips} from '@codemirror/view';

const space = {left: 0, top: 0, right: 320, bottom: 140};
const edges = ({left, top, right, bottom}) => [left, top, right, bottom];
const rows = [];

function capture(position, cases) {
    const slot = new Compartment();
    const mount = document.body.appendChild(document.createElement('div'));
    mount.style.cssText = 'position:absolute;left:0;top:20px;width:320px';
    const parent = position === 'absolute' ? document.body.appendChild(document.createElement('div')) : null;
    if (parent) parent.style.cssText = 'position:absolute;left:160px;top:20px;width:100px;height:80px;transform:scale(2);transform-origin:0 0';
    let anchor = null;
    const tip = {pos: 0, arrow: true, create() {
        const dom = document.createElement('div');
        dom.className = 'tooltip-probe';
        return {dom, getCoords: () => anchor};
    }};
    const config = parent ? {position, parent} : {position};
    const view = new EditorView({doc: 'abc', parent: mount, extensions: [
        EditorView.theme({
            '&': {height: '120px'},
            '.cm-tooltip.tooltip-probe': {width: '40px', height: '20px'},
        }),
        tooltips({...config, tooltipSpace: () => space}),
        slot.of(showTooltip.of(null)),
    ]});
    const steps = [];
    let active = false, boxSize;
    for (const [name, x, nextActive = true] of cases) {
        anchor = x === null ? null : {left: x, right: x, top: 48, bottom: 64};
        if (nextActive !== active) {
            active = nextActive;
            view.dispatch({effects: slot.reconfigure(showTooltip.of(active ? tip : null))});
        }
        repositionTooltips(view);
        view.measure();
        const box = (parent ?? mount).querySelector('.cm-tooltip');
        if (Boolean(box) !== active || !view.inView) throw Error(`unexpected view state: ${name}`);
        const visible = box && box.style.top !== '-10000px';
        if (visible && box.style.position !== position) throw Error(`unexpected positioning mode: ${name}`);
        if (visible && !boxSize) {
            const {width, height} = box.getBoundingClientRect();
            boxSize = [width, height];
        }
        steps.push({name, active, anchor: anchor && edges(anchor),
            placement: visible ? [parseFloat(box.style.left), parseFloat(box.style.top),
                parseFloat(box.querySelector('.cm-tooltip-arrow').style.left)] : null});
    }
    const {left, top} = (parent?.firstElementChild ?? view.dom).getBoundingClientRect();
    const scaled = parent?.getBoundingClientRect();
    rows.push({position, space: edges(space), visible: edges(view.scrollDOM.getBoundingClientRect()),
        parentOrigin: [left, top], scale: parent ? [scaled.width / parent.offsetWidth, scaled.height / parent.offsetHeight] : [1, 1],
        lineHeight: view.defaultLineHeight, boxSize, steps});
    view.destroy();
    mount.remove();
    parent?.remove();
}

capture('fixed', [
    ['starts at zero', 14.75],
    ['large move', 34.75],
    ['exactly one from truncated left', 35],
    ['fractional move exceeds truncated threshold', 35.25],
    ['small move back', 34.5],
    ['missing anchor', null],
    ['retained after hiding', 35.5],
    ['removed', null, false],
    ['recreated at zero', 14.75],
]);
capture('absolute', [
    ['starts at zero with a negative candidate', 172.5],
    ['large scaled move', 152.5],
    ['exactly one from truncated negative left', 152],
    ['fractional move exceeds scaled threshold', 151.5],
]);

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
