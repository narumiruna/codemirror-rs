// Replay with crates/parity-tests/tests/fixtures/capture_browser_fixture.mjs and @codemirror/merge.
import {MergeView} from '@codemirror/merge';
import {EditorState} from '@codemirror/state';

function bytePositions(raw, separator) {
    const positions = [0];
    let units = 0, bytes = 0;
    for (const scalar of raw.match(/\r\n|[\s\S]/gu) ?? []) {
        units += scalar === separator ? 1 : scalar.length;
        bytes += new TextEncoder().encode(scalar).length;
        positions[units] = bytes;
    }
    return positions;
}

const head = 'lead 😀\n';
const bridge = 'shared one\nshared two\nshared three\n';
const examples = [
    ['all and copy to B', 'a-b', 'a-to-b', 'full', 0, '\n'],
    ['inclusive end and reversed orientation', 'b-a', 'a-to-b', 'toFirst', 0, '\r\n'],
    ['A start above viewport', 'a-b', 'b-to-a', 'insideA', null, '\r\n'],
    ['B start above viewport', 'a-b', 'b-to-a', 'insideB', null, '\n'],
    ['A start after viewport', 'a-b', 'a-to-b', 'beforeA', null, '\n'],
    ['B start after viewport', 'a-b', 'a-to-b', 'beforeB', null, '\r\n'],
    ['insertion at EOF and copy to A', 'a-b', 'b-to-a', 'last', 1, '\r\n'],
    ['disabled', 'a-b', undefined, 'full', null, '\n'],
];

globalThis.nativeSupport = examples.map(([name, orientation, destination, clip, activate, separator]) => {
    const raw = [head + 'old A\n' + bridge, head + 'new B\nextra B\n' + bridge + 'last 🍋\n']
        .map(text => text.replaceAll('\n', separator));
    const docs = raw.map(doc => ({doc, extensions: EditorState.lineSeparator.of(separator)}));
    const pair = new MergeView({a: docs[0], b: docs[1], revertControls: 'a-to-b', parent: document.body});
    try {
        pair.reconfigure({orientation, revertControls: destination});
        const views = [pair.a, pair.b];
        const offsets = raw.map(text => bytePositions(text, separator));
        const [first, last] = pair.chunks;
        const limits = views.map(view => ({from: 0, to: view.state.doc.length}));
        if (clip === 'toFirst') {
            limits[0].to = first.fromA;
            limits[1].to = first.fromB;
        } else if (clip === 'insideA') limits[0].from = first.fromA + 1;
        else if (clip === 'insideB') limits[1].from = first.fromB + 1;
        else if (clip === 'beforeA') limits[0].to = first.fromA - 1;
        else if (clip === 'beforeB') limits[1].to = first.fromB - 1;
        else if (clip === 'last') {
            limits[0] = {from: last.fromA, to: last.fromA};
            limits[1] = {from: last.fromB, to: last.fromB};
        }
        const viewports = limits.map(({from, to}, i) => [offsets[i][from], offsets[i][to]]);
        for (const [i, view] of views.entries()) {
            Object.defineProperty(view, 'viewport', {configurable: true, value: limits[i]});
        }
        const queries = [];
        Object.defineProperty(pair.a, 'lineBlockAt', {configurable: true, value(pos) {
            const top = pair.a.state.doc.lineAt(pos).number * 20 + 0.5;
            queries.push([offsets[0][pos], top]);
            return {top};
        }});
        if (pair.revertDOM) pair.updateRevertButtons();
        const elements = [...(pair.revertDOM?.children ?? [])];
        const buttons = elements.map(button => {
            const chunk = Number(button.dataset.chunk);
            const {fromA, fromB} = pair.chunks[chunk];
            return [chunk, offsets[0][fromA], offsets[1][fromB], parseFloat(button.style.top), button.textContent];
        });
        let applied = null;
        if (activate !== null) {
            const button = elements.find(element => Number(element.dataset.chunk) === activate);
            const event = new MouseEvent('mousedown', {bubbles: true, cancelable: true});
            if (!button || button.dispatchEvent(event)) throw Error(`control did not handle ${name}`);
            applied = views.map(view => view.state.sliceDoc());
        }
        return JSON.stringify({name, raw, orientation, destination: destination ?? null, viewports, queries, buttons, activate, applied});
    } finally {
        pair.destroy();
    }
});
