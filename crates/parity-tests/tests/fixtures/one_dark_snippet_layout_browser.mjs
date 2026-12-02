import {clearSnippet, snippet} from '@codemirror/autocomplete';
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const template = '🦀 ${1} = ${2:word} + ${3} ${0} ';
const theme = new Compartment();
const view = new EditorView({parent: document.body, extensions: [theme.of(oneDarkTheme)]});
document.body.style.backgroundColor = 'white';
view.contentDOM.style.fontFamily = 'monospace';
view.contentDOM.style.lineHeight = '1.2';
snippet(template)(view, null, 0, 0);

const rows = [{template}];
const encoder = new TextEncoder();
const scale = devicePixelRatio;
let lastBoxes;
let release;

function adjacentTextBox(widget, side) {
    let node = widget[side];
    while (node && node.nodeType !== Node.TEXT_NODE) node = node[side];
    if (!node) throw new Error(`No adjacent text: ${side}`);
    const range = new Range();
    range.selectNodeContents(node);
    return range.getBoundingClientRect();
}

function byte(pos) {
    if (pos == null) return null;
    return encoder.encode(view.state.doc.sliceString(0, pos)).length;
}

async function screenshotColumns(png, boxes, background) {
    const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
    const context = new OffscreenCanvas(image.width, image.height).getContext('2d');
    context.drawImage(image, 0, 0);
    image.close();
    return boxes.map(box => {
        // Include the columns just outside the left and right stroke edges.
        const [x, y, width, height] = [box.left, box.top, box.width, box.height]
            .map(value => Math.round(value * scale));
        const pixels = context.getImageData(x - 1, y, width + 2, height).data;
        return Array.from({length: width + 2}, (_, column) => Array.from({length: height}, (_, row) => {
            const offset = (row * (width + 2) + column) * 4;
            const rgba = [...pixels.slice(offset, offset + 4)]
                .map(channel => channel.toString(16).padStart(2, '0')).join('');
            if (rgba === background) return '.';
            if (rgba === '888888ff') return '#';
            throw new Error(`Unexpected paint ${rgba} at ${x - 1 + column},${y + row}`);
        }).join(''));
    });
}

globalThis.snippetLayout = {
    async measure(name, fontPx) {
        view.contentDOM.style.fontSize = `${fontPx}px`;
        if (name === 'light-large') view.dispatch({effects: theme.reconfigure([])});
        if (name === 'cleared' && !clearSnippet(view)) throw new Error('No snippet to clear');
        await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));

        const widgets = [...view.contentDOM.querySelectorAll('.cm-snippetFieldPosition')];
        const boxes = widgets.map(widget => widget.getBoundingClientRect());
        const markers = widgets.map((widget, index) => {
            const box = boxes[index];
            const before = adjacentTextBox(widget, 'previousSibling');
            const after = adjacentTextBox(widget, 'nextSibling');
            const x = box.left + box.width / 2;
            const hit = dy => byte(view.posAtCoords({x, y: box.top + dy / scale}));
            return {
                byte: byte(view.posAtDOM(widget)),
                box: [box.left - before.right, box.top - before.top, box.width, box.height],
                advance: after.left - before.right,
                hits: [hit(0.5), hit(Math.round(box.width * scale) + 0.5)],
            };
        });
        if (boxes.length) lastBoxes = boxes;
        const {anchor, head} = view.state.selection.main;
        rows.push({name, scale, fontPx, doc: view.state.doc.toString(), selection: [byte(anchor), byte(head)], markers});
    },
    async recordPixels(png) {
        const row = rows.at(-1);
        const background = row.name === 'one-dark' ? '282c34ff' : 'ffffffff';
        const [first, ...rest] = await screenshotColumns(png, lastBoxes, background);
        if (!rest.every(columns => JSON.stringify(columns) === JSON.stringify(first))) {
            throw new Error('Different paint among position markers');
        }
        row.raster = {background, columns: first};
    },
    finish() {
        view.destroy();
        globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
        release();
    },
};
await new Promise(done => { release = done; });
