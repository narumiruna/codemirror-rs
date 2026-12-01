// Replay with capture_browser_fixture.mjs and @codemirror/view.
import {EditorView} from '@codemirror/view';

const doc = Array.from({length: 20}, () => 'text '.repeat(32)).join('\n');
const rows = [];
function capture(name, split, cover, points) {
    const outer = document.body.appendChild(document.createElement('div'));
    outer.style.cssText = 'position:absolute;left:30px;top:40px;width:270px;height:145px;';
    if (split) outer.style.overflow = 'hidden auto';
    const inner = outer.appendChild(document.createElement('div'));
    if (split) inner.style.cssText = 'margin-left:12px;width:220px;height:680px;overflow:auto hidden';
    const view = new EditorView({doc, parent: inner, extensions: cover.map(edges =>
        EditorView.coveredMargins.of(view => ({elt: view.dom, ...edges}))),
    });
    const move = (target, type, [clientX, clientY]) => target.dispatchEvent(new MouseEvent(type, {
        clientX, clientY, bubbles: true, cancelable: true, button: 0,
        buttons: type === 'mouseup' ? 0 : 1, detail: 1,
    }));
    try {
        view.scrollDOM.style.overflow = 'visible';
        view.posAndSideAtCoords = () => ({pos: 1, assoc: 1});
        move(view.contentDOM, 'mousedown', [70, 80]);
        const drag = view.inputState.mouseSelection;
        if (!drag || drag.dragging !== false) throw new Error('expected active pointer selection');
        if (drag.scrollParents.x !== (split ? inner : null) || drag.scrollParents.y !== (split ? outer : null)) {
            throw new Error('unexpected pointer scroll parents');
        }
        const x = drag.scrollParents.x?.getBoundingClientRect();
        const y = drag.scrollParents.y?.getBoundingClientRect();
        const bounds = {left: x?.left ?? 0, right: x?.right ?? innerWidth,
            top: y?.top ?? 0, bottom: y?.bottom ?? innerHeight};
        for (const point of points(bounds)) {
            move(document, 'mousemove', point);
            const {x, y} = drag.scrollSpeed;
            rows.push({name, bounds, cover, point, delta: [x, y], armed: drag.scrolling >= 0});
        }
        move(document, 'mouseup', [70, 80]);
        if (drag.scrolling >= 0 || view.inputState.mouseSelection) throw new Error('gesture did not stop');
    } finally {
        view.destroy();
        outer.remove();
    }
}

capture('window', false, [], ({left, right, top, bottom}) => [
    [left + 7, top + 7], [left + 6, top + 6], [left, top], [left - 3, top - 19],
    [right - 7, bottom - 7], [right - 6, bottom - 6], [right, bottom], [right + 19, bottom + 3],
    [left - 2, bottom + 2], [right + 2, top - 2], [left + 6, top + 20],
    [left + 20, bottom - 6], [left + 20, top + 20],
]);
capture('split parents with intersecting covers', true,
    [{left: 65, bottom: 170}, {left: 80, top: 55, right: 230}, {top: 48, bottom: 190}], () => [
        [87, 62], [86, 61], [80, 55], [50, 40], [223, 163], [224, 164],
        [230, 170], [255, 183], [80, 170], [230, 55], [155, 110],
    ]);
capture('overlapping activation bands prefer start', true, [{left: 100, right: 110, top: 90, bottom: 90}], () => [
    [104, 90], [106, 96], [107, 97], [110, 82],
]);
// The two overlays cover the full scrollport on both axes. Keep sending
// document-level moves during the drag, including past the clipped edges.
capture('opposing covers cross both axes', true, [{left: 150, top: 110}, {right: 130, bottom: 100}], () => [
    [140, 105], [156, 116], [157, 117], [157, 80],
]);

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
