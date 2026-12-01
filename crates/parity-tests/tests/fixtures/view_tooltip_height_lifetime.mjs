// Capture with capture_browser_fixture.mjs, headless Chromium, and the pinned @codemirror/view.
import {Compartment} from '@codemirror/state';
import {EditorView, repositionTooltips, showTooltip, tooltips} from '@codemirror/view';

const slot = new Compartment();
const rows = [];
const space = {left: 0, top: 0, right: 240, bottom: 200};
const edges = ({left, top, right, bottom}) => [left, top, right, bottom];
let anchor, content, boxCount = 0;
const create = () => {
    const dom = document.createElement('div');
    dom.style.cssText = 'inline-size:60px;border:0;overflow:hidden';
    content = dom.appendChild(document.createElement('div'));
    boxCount++;
    return {dom, getCoords: () => anchor};
};
const tip = {pos: 0, above: true, strictSide: true, clip: false, create};
const shown = showTooltip.of(tip), removed = showTooltip.of(null);
const view = new EditorView({doc: 'abc', parent: document.body, extensions: [
    slot.of(shown), tooltips({position: 'fixed', tooltipSpace: () => space}),
]});

function place(name, y, naturalHeight) {
    anchor = y == null ? null : {left: 80, top: y, right: 80, bottom: y + 10};
    content.style.blockSize = `${naturalHeight}px`;
    const box = content.parentElement;
    const measured = box.getBoundingClientRect();
    repositionTooltips(view);
    view.measure();
    if (!view.inView || !box.isConnected) throw Error('tooltip must be installed in a visible editor');
    const placement = box.style.top === '-10000px' ? null : [
        parseFloat(box.style.top), box.style.height ? parseFloat(box.style.height) : null,
    ];
    rows.push(JSON.stringify({name, box: boxCount, space: edges(space),
        visible: edges(view.scrollDOM.getBoundingClientRect()), lineHeight: view.defaultLineHeight,
        anchor: anchor && edges(anchor), size: [measured.width, measured.height], placement}));
}

try {
    place('initial unconstrained height', 100, 60);
    place('hidden for too little space does not save height', 3, 68);
    place('use current height before the first constraint', 100, 74);
    place('resize and save the pre-resize height', 36, 74);
    place('grow again from the constrained measurement', 55, 74);
    place('no anchor hides the same box', null, 74);
    place('restore unrestricted size after hiding', 100, 74);
    place('same box uses its saved height after content shrinks', 100, 28);
    place('same box can be constrained using its saved height again', 44, 28);
    view.dispatch({effects: slot.reconfigure(removed)});
    if (view.dom.querySelector('.cm-tooltip')) throw Error('box should be removed');
    rows.push(JSON.stringify({name: 'remove without measuring', box: null}));
    view.dispatch({effects: slot.reconfigure(shown)});
    place('new box measures its own current height', 44, 28);
} finally {
    view.destroy();
}

globalThis.nativeSupport = rows;
