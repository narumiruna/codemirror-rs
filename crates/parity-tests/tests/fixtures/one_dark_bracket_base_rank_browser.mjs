// Capture using capture_browser_fixture.mjs, @codemirror/theme-one-dark, and capture_static_browser_driver.mjs.
import {EditorState, Prec} from '@codemirror/state';
import {bracketMatching} from '@codemirror/language';
import {oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const brackets = bracketMatching();
const custom = EditorView.theme({'&.cm-focused .cm-matchingBracket': {backgroundColor: '#2468ac80'}});
const options = [
    ['base only', [brackets]],
    ['base stays lowest inside a default group', [brackets, oneDarkTheme]],
    ['base before theme at lowest', [Prec.lowest([brackets, oneDarkTheme])]],
    ['theme before base at lowest', [Prec.lowest([oneDarkTheme, brackets])]],
    ['default override after lowest group', [Prec.lowest([brackets, oneDarkTheme]), custom]],
    ['lowest override after base', [Prec.lowest([brackets, custom, oneDarkTheme])]],
    ['lowest override before base', [Prec.lowest([custom, brackets, oneDarkTheme])]],
];

const capture = (extensions, matched) => {
    const doc = matched ? '()' : '(';
    const state = EditorState.create({doc, selection: {anchor: 1}, extensions});
    const view = new EditorView({state, parent: document.body});
    try {
        view.focus();
        view.measure();
        if (!view.dom.classList.contains('cm-focused')) throw Error('editor did not obtain focus');
        const node = view.dom.querySelector(matched ? '.cm-matchingBracket' : '.cm-nonmatchingBracket');
        if (!node) throw Error(`missing ${matched ? 'matching' : 'nonmatching'} mark`);
        const [, channels] = /rgba\(([^)]+)\)/.exec(getComputedStyle(node).backgroundColor);
        const [r, g, b, a] = channels.split(',').map(Number);
        return ((r << 24) | (g << 16) | (b << 8) | Math.round(a * 255)) >>> 0;
    } finally {
        view.destroy();
    }
};

globalThis.nativeSupport = options.map(([step, config]) => JSON.stringify({step, matching: capture(config, true), nonmatching: capture(config, false)}));
