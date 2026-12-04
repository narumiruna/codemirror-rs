// Capture with capture_browser_fixture.mjs, @codemirror/merge,@codemirror/theme-one-dark,
// and capture_static_browser_driver.mjs.
import {MergeView, unifiedMergeView} from '@codemirror/merge';
import {Compartment} from '@codemirror/state';
import {syntaxHighlighting} from '@codemirror/language';
import {oneDarkHighlightStyle, oneDarkTheme} from '@codemirror/theme-one-dark';
import {EditorView} from '@codemirror/view';

const a = 'keep\nold value\nend';
const b = 'keep\nnew value\nend';
const theme = new Compartment();
const request = new Compartment();
const extensions = [theme.of([]), request.of([])];
const pair = new MergeView({a: {doc: a, extensions}, b: {doc: b, extensions}, gutter: true, parent: document.body});
const unified = new EditorView({doc: b, parent: document.body,
    extensions: [...extensions, unifiedMergeView({original: a, gutter: true, syntaxHighlightDeletions: false})]});

const packed = css => {
    const [, raw] = /rgba?\(([^)]+)\)/.exec(css);
    const [r, g, b, a = 1] = raw.split(',').map(Number);
    return ((r << 24) | (g << 16) | (b << 8) | Math.round(a * 255)) >>> 0;
};
const style = (editor, gutterSelector, textSelector) => {
    const gutter = editor.dom.querySelector(gutterSelector);
    const text = editor.dom.querySelector(textSelector);
    if (!gutter || !text) throw Error(`missing ${gutterSelector} or ${textSelector}`);
    const paint = getComputedStyle(text);
    if (paint.backgroundPositionY !== '100%' || !paint.backgroundSize.startsWith('100% ')) throw Error(`expected underline for ${textSelector}: ${paint.backgroundPosition}/${paint.backgroundSize}/${paint.backgroundColor}/${paint.backgroundImage}`);
    return [packed(getComputedStyle(gutter).backgroundColor), packed(paint.backgroundImage), Number.parseInt(paint.backgroundSize.split(' ')[1])];
};
const rows = [];
const capture = (step, configs = []) => {
    for (const [editor, effects] of configs) editor.dispatch({effects});
    const side = editor => style(editor, '.cm-changedLineGutter', '.cm-changedText');
    const markedDeletion = getComputedStyle(unified.dom.querySelector('.cm-deletedChunk .cm-deletedText'));
    if (markedDeletion.backgroundImage !== 'none') throw Error('unified widget has unexpected underline');
    const gutter = getComputedStyle(unified.dom.querySelector('.cm-deletedLineGutter'));
    rows.push(JSON.stringify({step, paints: [side(pair.a), side(pair.b), [packed(gutter.backgroundColor), packed(markedDeletion.backgroundColor)]]}));
};

try {
    const active = syntaxHighlighting(oneDarkHighlightStyle);
    const dark = EditorView.theme({}, {dark: true});
    capture('light');
    capture('syntax only', [pair.a, pair.b, unified].map(editor => [editor, theme.reconfigure(active)]));
    capture('theme on original and unified', [pair.a, unified].map(editor => [editor, theme.reconfigure(oneDarkTheme)]));
    capture('dark request does not need a theme', [[pair.b, request.reconfigure(dark)], [unified, request.reconfigure(dark)]]);
    capture('remove One Dark', [pair.a, unified].map(editor => [editor, theme.reconfigure([])]));
    capture('remove last dark request', [pair.b, unified].map(editor => [editor, request.reconfigure([])]));
    globalThis.nativeSupport = rows;
} finally {
    unified.destroy();
    pair.destroy();
}
