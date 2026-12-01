// Run with capture_browser_fixture.mjs, headless Chromium, and the pinned @codemirror/view archives.
import {Compartment} from '@codemirror/state';
import {EditorView, repositionTooltips, showTooltip, tooltips} from '@codemirror/view';

const slot = new Compartment();
const mount = document.body.appendChild(document.createElement('div'));
mount.style.cssText = 'position:absolute;left:40px;top:20px;width:320px;transform:translateX(10px)';
const space = {left: 0, top: 30, right: 400, bottom: 160};
const edges = ({left, top, right, bottom}) => [left, top, right, bottom];
let anchor = {left: 104, right: 104, top: 48, bottom: 64};
const tip = {pos: 0, above: true, create() {
    const dom = document.createElement('div');
    dom.className = 'tooltip-installation-probe';
    return {dom, getCoords: () => anchor};
}};
const shown = showTooltip.of(tip);
const view = new EditorView({doc: 'abc', parent: mount, extensions: [
    EditorView.theme({
        '&': {height: '120px'},
        '.cm-tooltip.tooltip-installation-probe': {width: '40px', height: '20px'},
    }),
    tooltips({tooltipSpace: () => space}),
    slot.of(shown),
]});
const rows = [];

function capture(name, registration, forceAbsolute) {
    repositionTooltips(view);
    view.measure();
    const box = mount.querySelector('.cm-tooltip');
    if (Boolean(box) !== (registration === 'shown') || !view.inView)
        throw Error(`unexpected view state: ${name}`);
    const {left, top} = view.dom.getBoundingClientRect();
    rows.push({name, registration, forceAbsolute, anchor: edges(anchor), space: edges(space),
        visible: edges(view.scrollDOM.getBoundingClientRect()), parentOrigin: [left, top],
        lineHeight: view.defaultLineHeight,
        placement: box && {position: box.style.position, left: parseFloat(box.style.left),
            top: parseFloat(box.style.top), above: box.classList.contains('cm-tooltip-above')}});
}

capture('transformed parent forces absolute and flips the side', 'shown', true);
mount.style.transform = '';
anchor = {...anchor, top: 82, bottom: 98};
capture('untransformed parent keeps absolute and the flipped side', 'shown', false);
view.dispatch({effects: slot.reconfigure(showTooltip.of(null))});
capture('null input removes the box but not the manager', 'null', false);
view.dispatch({effects: slot.reconfigure(shown)});
capture('new box uses the preferred side but retains absolute positioning', 'shown', false);
view.dispatch({effects: slot.reconfigure(showTooltip.computeN([], () => []))});
capture('empty computed input also keeps the manager', 'empty', false);
view.dispatch({effects: slot.reconfigure(shown)});
capture('new box still uses absolute positioning', 'shown', false);
anchor = {...anchor, top: 48, bottom: 64};
capture('existing box flips below again', 'shown', false);
view.dispatch({effects: slot.reconfigure([])});
capture('removing the last registration destroys the manager', 'absent', false);
view.dispatch({effects: slot.reconfigure(shown)});
anchor = {...anchor, top: 82, bottom: 98};
capture('new manager uses fixed positioning and the preferred side', 'shown', false);

view.destroy();
mount.remove();
globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
