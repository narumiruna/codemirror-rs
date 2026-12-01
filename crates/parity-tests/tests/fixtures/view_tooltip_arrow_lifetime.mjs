// Run with capture_browser_fixture.mjs, headless Chromium, and the pinned @codemirror/view archives.
import {Compartment} from '@codemirror/state';
import {
    EditorView, activateHover, closeHoverTooltip, closeHoverTooltips, hoverTooltip,
    repositionTooltips, showTooltip, tooltips,
} from '@codemirror/view';

const slot = new Compartment();
const mount = document.body.appendChild(document.createElement('div'));
mount.style.cssText = 'position:absolute;left:0;top:20px;inline-size:320px';
const space = {left: 0, top: 0, right: 320, bottom: 140};
const edges = ({left, top, right, bottom}) => [left, top, right, bottom];
let anchor;
const getCoords = () => anchor;
const create = () => {
    const dom = document.createElement('div');
    dom.className = 'arrow-lifetime-probe';
    return {dom, getCoords};
};
const plain = hoverTooltip(() => ({pos: 0, create}));
const arrow = hoverTooltip(() => ({pos: 0, arrow: true, create}));
const view = new EditorView({doc: 'abc', parent: mount, extensions: [
    EditorView.theme({
        '&': {blockSize: '120px'},
        '.cm-tooltip.arrow-lifetime-probe, .cm-tooltip-hover': {inlineSize: '40px', blockSize: '20px'},
    }),
    tooltips({position: 'fixed', tooltipSpace: () => space}),
    slot.of(showTooltip.of(null)), plain, arrow,
]});
const rows = [];
const lifetimes = new WeakMap();
let latest = 0;
function record(name, action, x) {
    anchor = {left: x, right: x, top: 48, bottom: 64};
    switch (action) {
        case 'direct-off':
        case 'direct-on':
            view.dispatch({effects: slot.reconfigure(showTooltip.of({pos: 0, arrow: action === 'direct-on', create}))});
            break;
        case 'direct-close':
            view.dispatch({effects: slot.reconfigure(showTooltip.of(null))});
            break;
        case 'hover-off':
        case 'hover-on':
            activateHover(view, 0, 1, {tooltip: action === 'hover-off' ? plain : arrow});
            break;
        case 'hover-close-arrow':
            view.dispatch({effects: closeHoverTooltip(arrow)});
            break;
        case 'hover-close-all':
            view.dispatch({effects: closeHoverTooltips});
            break;
        default: throw Error(action);
    }
    const measure = x !== null;
    if (measure) {
        repositionTooltips(view);
        view.measure();
    }
    if (!view.inView) throw Error('editor must be visible');
    const box = mount.querySelector('.cm-tooltip');
    if (box && !lifetimes.has(box)) lifetimes.set(box, ++latest);
    const arrowNode = box?.querySelector('.cm-tooltip-arrow');
    const placement = measure && box && box.style.top !== '-10000px'
        ? [parseFloat(box.style.left), parseFloat(box.style.top),
            arrowNode?.style.left ? parseFloat(arrowNode.style.left) : null]
        : null;
    rows.push(JSON.stringify({name, action, measure, space: edges(space),
        visible: edges(view.scrollDOM.getBoundingClientRect()), lineHeight: view.defaultLineHeight,
        anchor: measure ? edges(anchor) : null, box: box ? lifetimes.get(box) : null,
        arrowNode: Boolean(arrowNode), placement}));
}

record('direct box created without arrow', 'direct-off', 80);
record('enabling flag does not add an arrow to that box', 'direct-on', 96);
record('remove box without a measure pass', 'direct-close', null);
record('new box creates and positions arrow against the left edge', 'direct-on', 12);
record('disabling flag stops counting arrow height but leaves its last coordinate', 'direct-off', 96);
record('enabling flag again resumes positioning the installed arrow', 'direct-on', 113);
record('remove the arrow box without measuring', 'direct-close', null);
record('create box without arrow before measuring', 'direct-off', null);
record('first measure uses the new box birth flag, not the current flag', 'direct-on', 130);
record('remove direct box', 'direct-close', null);
record('hover host created from a plain section', 'hover-off', 80);
record('arrow section added to live host does not add arrow', 'hover-on', 96);
record('close all sections without measuring', 'hover-close-all', null);
record('hover host created from an arrow section', 'hover-on', 12);
record('add a plain section to live host', 'hover-off', 13);
record('remove only arrow section; retain arrow position', 'hover-close-arrow', 96);
record('restore arrow section; update retained arrow position', 'hover-on', 113);

view.destroy();
mount.remove();
globalThis.nativeSupport = rows;
