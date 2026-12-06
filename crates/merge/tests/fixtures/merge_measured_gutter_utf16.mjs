// Capture with capture_browser_fixture.mjs, @codemirror/merge (6.13.0), and capture_static_browser_driver.mjs.
import {acceptChunk, unifiedMergeView} from '@codemirror/merge';
import {EditorState, Text} from '@codemirror/state';
import {BlockType, Decoration, EditorView, WidgetType} from '@codemirror/view';

const units = text => text.split('').map(unit => unit.charCodeAt(0));
const roles = [
    ['cm-deletedLineGutter', 'deleted-block'],
    ['cm-changedLineGutter', 'changed-line'],
    ['cm-inlineChangedLineGutter', 'inline-changed-line'],
];
const tick = () => new Promise(requestAnimationFrame);
const round = n => Math.round(n * 1000) / 1000;

// Read layout input from the public block API. Read the expected gutter
// separately from its DOM: class, CSS height, and CSS margin above the row.
async function observe(view, action) {
    await tick();
    await tick();
    const geometry = [];
    for (const line of view.viewportLineBlocks) {
        let firstText = true;
        for (const block of Array.isArray(line.type) ? line.type : [line]) {
            let kind;
            if (block.type === BlockType.Text && firstText) {
                firstText = false;
                kind = 'text';
            } else if (block.widget?.dom?.classList.contains('cm-deletedChunk')) {
                kind = 'deletion';
            }
            if (kind) geometry.push([kind, block.from, round(block.top), round(block.height)]);
        }
    }
    const gutter = [...view.dom.querySelector('.cm-changeGutter').children].map(node => {
        const role = roles.find(([cls]) => node.classList.contains(cls));
        if (!role) throw Error(`unexpected row: ${node.className}`);
        return [role[1], round(parseFloat(node.style.height)), round(parseFloat(node.style.marginTop || '0'))];
    });
    return {action, viewport: [view.viewport.from, view.viewport.to], geometry, gutter,
        padding: view.documentPadding.top, scale: view.scaleY};
}

const rows = [];
async function profile(name, a, b, options, actions, extras = []) {
    const size = EditorView.theme({
        '&': {width: '214px'},
        '.cm-content': {font: '14px/19.5px monospace', padding: '7px 0 9px'},
        '.cm-collapsedLines': {height: '27px'},
    });
    const view = new EditorView({doc: Text.of(b), parent: document.body, extensions: [
        size, EditorView.lineWrapping, EditorState.lineSeparator.of('\r\n'), extras,
        unifiedMergeView({original: Text.of(a), syntaxHighlightDeletions: false, mergeControls: false, ...options}),
    ]});
    try {
        const steps = [await observe(view, {kind: 'initial'})];
        for (const action of actions) {
            if (action.kind === 'expand') {
                const node = view.contentDOM.querySelector('.cm-collapsedLines');
                if (!node || view.posAtDOM(node) !== action.at) throw Error('missing collapse control');
                node.click();
            } else if (action.kind === 'open-gap') {
                const node = view.contentDOM.querySelector('.cm-deletedChunk .cm-collapsedLines');
                if (!node) throw Error('missing deletion gap');
                const state = view.state;
                node.click();
                if (view.state !== state) throw Error('opening a gap edited the state');
            } else if (action.kind === 'accept') {
                if (!acceptChunk(view, action.at)) throw Error('missing chunk to accept');
            } else if (action.kind === 'edit') {
                view.dispatch({changes: {from: action.at, to: action.at + 1, insert: Text.of([String.fromCharCode(action.unit)])}});
            }
            steps.push(await observe(view, action));
        }
        return {name, a: a.map(units), b: b.map(units), options, steps};
    } finally {
        view.destroy();
    }
}

const eofHeader = 'prefix 😀';
rows.push(await profile('virtual EOF collapse, then wrapped change',
    [eofHeader, 'OLD\ud800'], [eofHeader, 'new \udc00 '.repeat(9)],
    {collapseUnchanged: {margin: 0, minSize: 1}}, [
        {kind: 'expand', at: 0},
        {kind: 'expand', at: eofHeader.length + 1},
        {kind: 'accept', at: eofHeader.length + 1},
    ]));

class ForeignWidget extends WidgetType {
    toDOM() { const dom = document.createElement('div'); dom.style.height = '15px'; return dom; }
}
const a = ['keep 😀 before [\ud800] then a long unchanged suffix for wrapping', 'common\r\ninside', 'old'];
const b = ['keep 😀 before [] then a long unchanged suffix for wrapping', 'common\r\ninside', 'new'];
rows.push(await profile('inline deletion with a foreign block and a surrogate-interior edit', a, b,
    {allowInlineDiffs: true}, [{kind: 'edit', at: 6, unit: 0xdc00}],
    EditorView.decorations.of(Decoration.set([
        Decoration.widget({widget: new ForeignWidget(), block: true, side: -2}).range(15),
    ]))));

const old = Array.from({length: 2120}, (_, i) => `old ${i} 😀`);
const gap = await profile('deletion gap remeasures without a transaction', ['head', ...old, 'tail'], ['head', 'tail'], {}, [
    {kind: 'open-gap'}, {kind: 'accept', at: 5},
]);
// Regenerate the large input in Rust instead of duplicating all its units.
gap.oldRows = old.length;
gap.a = ['head', 'tail'].map(units);
rows.push(gap);
rows.push(await profile('deletion widget in an empty draft', ['deleted 😀', '\ud800'], [''], {}, []));

globalThis.nativeSupport = rows.map(row => JSON.stringify(row));
