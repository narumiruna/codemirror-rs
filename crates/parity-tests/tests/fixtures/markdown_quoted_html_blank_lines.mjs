// Capture with capture_browser_fixture.mjs and Chromium. Pass
// @codemirror/lang-markdown,@codemirror/language,@codemirror/state.
import {foldable, syntaxTree} from '@codemirror/language';
import {markdown} from '@codemirror/lang-markdown';
import {EditorState} from '@codemirror/state';

const encoder = new TextEncoder();
globalThis.nativeSupport = [
    ['bare quote marker at EOF', '> <div>\n> text\n>'],
    ['spaced quote marker at EOF', '> <div>\n> text\n> '],
    ['nested element fold spans a blank quote line', '> <div>\n>  <section>\n>\n>    猫\n>  </section>\n> </div>'],
    ['more than one blank line with a quote prefix', '> <div>\n>\n> # HTML text\n>  \n> **also HTML**\n\n# Markdown'],
    ['nested quote markers with CRLF and supplementary text', '> > <div>\r\n> > 😀\r\n> >\r\n> > tail\r\n\r\n# Markdown'],
    ['quote inside a list item', '- > <div>\n  >\n  > HTML text\n- next'],
    ['closing tag at the start of a raw block', '> </div>\n>\n> still HTML\n# plain'],
    ['case-insensitive self-closing block tag', '> <HR/>\n>\n> # HTML text'],
    ['ordinary HTML stops at an unquoted spaces-only line', '> <section>\n>\n  \n> # Markdown'],
    ['an unquoted blank line still stops the HTML block', '> <div>\n>\n\n> # Markdown\n> text'],
    ['the end of an inner quote stops its HTML block', '> > <div>\n> >\n> # Markdown\n> text'],
    ['script closes on its end tag', '> <script>\n>\n> </script>\n>\n> # Markdown'],
    ['declaration closes on its end delimiter', '> <!DOCTYPE html>\n>\n> # Markdown'],
    ['top-level HTML still stops at a blank line', '<div>\n\n# Markdown\ntext'],
].map(([name, source]) => {
    const state = EditorState.create({doc: source, extensions: [
        EditorState.lineSeparator.of(source.includes('\r\n') ? '\r\n' : '\n'),
        markdown(),
    ]});
    const byteAt = pos => encoder.encode(state.sliceDoc(0, pos)).length;
    const nodes = [];
    syntaxTree(state).iterate({enter({name, from, to}) {
        nodes.push([name, byteAt(from), byteAt(to)]);
    }});
    const folds = [];
    for (let number = 1; number <= state.doc.lines; ++number) {
        const {from, to} = state.doc.line(number);
        const fold = foldable(state, from, to);
        folds.push(fold ? [byteAt(fold.from), byteAt(fold.to)] : null);
    }
    return JSON.stringify({name, source, nodes, folds});
});
