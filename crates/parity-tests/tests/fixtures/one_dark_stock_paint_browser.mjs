// Capture with capture_browser_fixture.mjs and @codemirror/theme-one-dark,@codemirror/lang-markdown.
import {Compartment, EditorSelection} from '@codemirror/state';
import {EditorView, drawSelection, highlightActiveLineGutter, lineNumbers} from '@codemirror/view';
import {foldEffect, codeFolding, syntaxHighlighting} from '@codemirror/language';
import {markdown} from '@codemirror/lang-markdown';
import {oneDark, oneDarkTheme, oneDarkHighlightStyle} from '@codemirror/theme-one-dark';

const output = [];
const add = row => output.push(JSON.stringify(row));
const mount = config => new EditorView({parent: document.body, ...config});
function rgb(css) {
    const match = /^rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)$/.exec(css);
    if (!match) throw new Error(`Not an RGB color: ${css}`);
    return [Number(match[1]), Number(match[2]), Number(match[3]), Math.round(Number(match[4] ?? 1) * 255)]
        .map(part => part.toString(16).padStart(2, '0')).join('');
}

const dark = EditorView.theme({}, {dark: true});
const theme = new Compartment(), draw = new Compartment();
const drawing = drawSelection({cursorBlinkRate: 0});
const selectionDoc = 'abc xyz';
const selection = EditorSelection.single(0, 3);
const view = mount({doc: selectionDoc, selection, extensions: [theme.of([]), draw.of([])]});
for (const [name, paint, drawn, focused] of [
    ['light-focused', [], true, true],
    ['light-blurred', [], true, false],
    ['dark-focused', dark, true, true],
    ['dark-blurred', dark, true, false],
    ['selection-focused', oneDarkTheme, true, true],
    ['selection-blurred', oneDarkTheme, true, false],
    ['ordinary-caret', oneDarkTheme, false, true],
    ['dark-caret', dark, false, true],
    ['light-caret', [], false, true],
]) {
    if (focused) view.focus();
    else view.contentDOM.blur();
    view.dispatch({effects: [theme.reconfigure(paint), draw.reconfigure(drawn ? drawing : [])]});
    view.measure();
    if (view.hasFocus !== focused || view.dom.classList.contains('cm-focused') !== focused ||
        !view.state.selection.eq(selection) || view.state.doc.toString() !== selectionDoc) {
        throw new Error(`Unexpected selection state: ${name}; focus ${view.hasFocus}/${view.dom.classList.contains('cm-focused')}; selection ${JSON.stringify(view.state.selection.toJSON())}`);
    }
    const mark = view.dom.querySelector('.cm-selectionLayer .cm-selectionBackground');
    const cursor = view.dom.querySelector('.cm-cursorLayer .cm-cursor-primary');
    if (Boolean(mark) !== drawn || Boolean(cursor) !== drawn ||
        (mark && (!mark.getBoundingClientRect().width || !mark.getBoundingClientRect().height))) {
        throw new Error(`Missing selection geometry: ${name}`);
    }
    const line = view.contentDOM.querySelector('.cm-line');
    add({kind: 'selection', name, dark: view.state.facet(EditorView.darkTheme), drawn, focused,
        drawnSelection: mark ? rgb(getComputedStyle(mark).backgroundColor) : null,
        drawnCursor: cursor && getComputedStyle(cursor).display !== 'none' ? rgb(getComputedStyle(cursor).borderLeftColor) : null,
        nativeCaret: rgb(getComputedStyle(view.contentDOM).caretColor),
        // A transparent pseudo-element without drawSelection can mean the browser uses its own paint.
        nativeSelection: rgb(getComputedStyle(line, '::selection').backgroundColor)});
}
view.destroy();

function surface(element, edge) {
    const style = getComputedStyle(element);
    const width = Number.parseFloat(style[`border${edge}Width`]);
    return {color: rgb(style.color), background: rgb(style.backgroundColor),
        border: width ? {width, color: rgb(style[`border${edge}Color`]), style: style[`border${edge}Style`]} : null};
}

const foldDoc = 'abc\nxyz\nabc';
const folded = mount({doc: foldDoc, extensions: [theme.of([]), lineNumbers(), highlightActiveLineGutter(), codeFolding()]});
folded.dispatch({effects: foldEffect.of({from: 1, to: 3})});
for (const [name, paint] of [['light', []], ['dark', dark], ['one-dark', oneDarkTheme], ['removed', []]]) {
    folded.dispatch({effects: theme.reconfigure(paint)});
    folded.measure();
    const fold = folded.dom.querySelector('.cm-foldPlaceholder');
    const gutter = folded.dom.querySelector('.cm-gutters-before');
    const active = gutter?.querySelector('.cm-activeLineGutter');
    if (fold?.textContent !== '…' || fold.closest('.cm-line')?.textContent !== 'a…' ||
        active?.textContent !== '1' || folded.state.doc.toString() !== foldDoc) {
        throw new Error(`Missing fold or active gutter: ${name}`);
    }
    add({kind: 'fold-and-gutter', name, dark: folded.state.facet(EditorView.darkTheme),
        placeholder: fold.textContent, fold: surface(fold, 'Top'), gutter: surface(gutter, 'Right'),
        active: surface(active, 'Right')});
}
folded.destroy();

// Read every rendered text fragment in the token's document range, not a containing line.
function tokenPaint(view, token) {
    const start = view.state.doc.toString().indexOf(token), end = start + token.length;
    const walker = document.createTreeWalker(view.contentDOM, NodeFilter.SHOW_TEXT);
    const pieces = [];
    let covered = 0;
    for (let node; (node = walker.nextNode());) {
        const from = view.posAtDOM(node), to = from + node.length;
        const size = Math.min(end, to) - Math.max(start, from);
        if (size <= 0) continue;
        covered += size;
        const {color, fontWeight, fontStyle, textDecorationLine} = getComputedStyle(node.parentElement);
        pieces.push({color: rgb(color), weight: Number(fontWeight), italic: fontStyle === 'italic', decoration: textDecorationLine});
    }
    if (start < 0 || covered !== token.length || pieces.some(piece => JSON.stringify(piece) !== JSON.stringify(pieces[0]))) {
        throw new Error(`Unexpected rendered fragments for ${token}`);
    }
    return pieces[0];
}

const doc = '# Heading\n🦀 Plain **Bold** *Italic* [Link](https://example.invalid) ***Both***';
const syntax = new Compartment(), combined = new Compartment();
const highlight = syntaxHighlighting(oneDarkHighlightStyle);
const markup = mount({doc, extensions: [markdown(), theme.of([]), syntax.of([]), combined.of([])]});
for (const [name, paint, styles, preset] of [
    ['bare', [], [], []], ['view-only', oneDarkTheme, [], []],
    ['split', oneDarkTheme, highlight, []], ['highlight-only', [], highlight, []],
    ['combined', [], [], oneDark], ['removed', [], [], []],
]) {
    markup.dispatch({effects: [theme.reconfigure(paint), syntax.reconfigure(styles), combined.reconfigure(preset)]});
    markup.measure();
    if (markup.state.doc.toString() !== doc || markup.state.selection.main.from !== 0 ||
        !markup.state.selection.main.empty) throw new Error(`Theme changed Markdown state: ${name}`);
    const editor = getComputedStyle(markup.dom);
    const tokens = Object.fromEntries(['Heading', 'Plain', 'Bold', 'Italic', 'Link', 'https://example.invalid', 'Both']
        .map(token => [token, tokenPaint(markup, token)]));
    add({kind: 'markdown', name, dark: markup.state.facet(EditorView.darkTheme),
        foreground: rgb(editor.color), background: rgb(editor.backgroundColor), tokens});
}
markup.destroy();
globalThis.nativeSupport = output;
