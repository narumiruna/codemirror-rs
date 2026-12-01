// Replay with capture_browser_fixture.mjs and @codemirror/theme-one-dark.
import {Compartment} from '@codemirror/state';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView, gutter, highlightActiveLineGutter, lineNumbers} from '@codemirror/view';

const dark = EditorView.theme({}, {dark: true});
const wrapper = EditorView.theme({'.cm-gutters': {
    color: '#123456', backgroundColor: '#abcdef80',
    borderLeftColor: '#987654', borderRightColor: '#654321',
}});
const active = EditorView.theme({'.cm-activeLineGutter': {
    color: '#f6d7c8', backgroundColor: 'transparent',
}});
const slot = new Compartment();
const doc = 'first line\nsecond line\nthird line';
const view = new EditorView({doc, selection: {anchor: 11}, parent: document.body, extensions: [
    slot.of([]), lineNumbers(), gutter({side: 'after', renderEmptyElements: true}),
    highlightActiveLineGutter(),
]});

function rgba(css) {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw Error(`Not an RGB color: ${css}`);
    return [match[1], match[2], match[3], Math.round(Number(match[4] ?? 1) * 255)]
        .map(n => Number(n).toString(16).padStart(2, '0')).join('');
}

function stroke(css, edge) {
    const style = css[`border${edge}Style`];
    const width = css[`border${edge}Width`];
    if (width === '0px' && (style === 'none' || style === 'solid')) return '-';
    if (style !== 'solid' || width !== '1px') throw Error(`Unexpected ${edge} stroke: ${style} ${width}`);
    return `1:${rgba(css[`border${edge}Color`])}`;
}

const rows = [];
try {
    for (const [step, dir, extensions] of [
        ['light', 'ltr', []], ['light-rtl', 'rtl', []], ['dark', 'ltr', [dark]],
        ['one-dark', 'ltr', [oneDarkTheme]], ['wrapper-light', 'ltr', [wrapper]],
        ['wrapper-dark', 'ltr', [dark, wrapper]], ['wrapper-first', 'ltr', [wrapper, oneDarkTheme]],
        ['theme-first', 'ltr', [oneDarkTheme, wrapper]], ['active-first', 'ltr', [active, wrapper, oneDarkTheme]],
        ['active-lower', 'ltr', [wrapper, oneDarkTheme, active]],
        ['theme-removed', 'ltr', [dark, wrapper, active]], ['removed', 'ltr', []],
    ]) {
        view.dispatch({effects: slot.reconfigure([EditorView.editorAttributes.of({dir}), extensions])});
        view.measure();
        const before = view.dom.querySelector('.cm-gutters-before');
        const after = view.dom.querySelector('.cm-gutters-after');
        const order = before.getBoundingClientRect().left < after.getBoundingClientRect().left;
        if (order !== (dir === 'ltr')) throw Error(`Unexpected gutter order: ${dir}`);
        for (const [side, dom] of [['before', before], ['after', after]]) {
            const cell = dom.querySelector('.cm-activeLineGutter');
            const ordinary = dom.querySelector('.cm-gutterElement:not(.cm-activeLineGutter):not([style*="visibility"])');
            if (!cell || !ordinary || dom.querySelectorAll('.cm-activeLineGutter').length !== 1)
                throw Error(`Missing regular or active gutter row: ${side}`);
            if (side === 'before' && (cell.textContent !== '2' || ordinary.textContent !== '1'))
                throw Error('Unexpected line-number rows');
            const surface = getComputedStyle(dom);
            const line = getComputedStyle(cell);
            const other = getComputedStyle(ordinary);
            if (other.color !== surface.color || rgba(other.backgroundColor) !== '00000000')
                throw Error(`Unexpected ordinary gutter row paint: ${side}`);
            rows.push([step, side, Number(view.state.facet(EditorView.darkTheme)),
                rgba(surface.color), rgba(surface.backgroundColor), rgba(line.color), rgba(line.backgroundColor),
                stroke(surface, 'Left'), stroke(surface, 'Right')].join('\t'));
        }
        if (view.state.doc.toString() !== doc || view.state.selection.main.anchor !== 11 ||
            view.state.selection.main.head !== 11) throw Error('Theme reconfiguration changed editor state');
    }
} finally {
    view.destroy();
}
globalThis.nativeSupport = rows;
