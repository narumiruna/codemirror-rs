// Capture with capture_browser_fixture.mjs and @codemirror/language.
import {
    Language, bracketMatching, defineLanguageFacet, languageDataProp, matchBrackets,
} from '@codemirror/language';
import {EditorView} from '@codemirror/view';
import {NodeType, Parser, Tree} from '@lezer/common';

const data = defineLanguageFacet();
const root = NodeType.define({id: 0, name: 'Document', top: true, props: [[languageDataProp, data]]});
const open = new Tree(NodeType.define({id: 1, name: '<'}), [], [], 2);
const close = new Tree(NodeType.define({id: 2, name: '>'}), [], [], 2);
const marked = new Language(data, new class extends Parser {
    createParse(input) {
        const length = input.length;
        return {parsedPos: length, stopAt() {}, advance: () => new Tree(root, [open, close], [0, length - 2], length)};
    }
}());

const cases = [
    ['BMP control', 'é <🌿> «b»', '<>«»'],
    ['supplementary prefix', 'é <🌿> «b»', '😀<>«»'],
    ['supplementary between pairs', 'é <🌿> «b»', '<>😀«»'],
    ['supplementary between endpoints', 'é <🌿>', '<😀>'],
    ['named siblings after supplementary prefix', '<<body>>', '😀<>', true],
    ['named siblings with surrogate mates', '<<body>>', '<😀>', true],
];
const encoder = new TextEncoder();
globalThis.nativeSupport = cases.flatMap(([name, source, brackets, syntax = false]) => {
    const byte = pos => {
        if (pos > 0 && /[\uDC00-\uDFFF]/u.test(source[pos] ?? ''))
            throw Error('Oracle range splits a scalar');
        return encoder.encode(source.slice(0, pos)).length;
    };
    const range = token => token ? [byte(token.from), byte(token.to)] : null;
    return [-1, 1].map(dir => {
        const pos = dir < 0 ? source.length : syntax ? 0 : source.indexOf('<');
        const view = new EditorView({doc: source, parent: document.body, selection: {anchor: pos},
            extensions: [bracketMatching({brackets}), syntax ? marked.extension : []]});
        try {
            const result = matchBrackets(view.state, pos, dir, {brackets});
            const marks = [...view.contentDOM.querySelectorAll('.cm-matchingBracket, .cm-nonmatchingBracket')]
                .map(node => {
                    const from = view.posAtDOM(node);
                    return [byte(from), byte(from + node.textContent.length), node.className];
                });
            return JSON.stringify({name, source, brackets, syntax, pos: byte(pos), dir,
                hit: result && [range(result.start), range(result.end), result.matched], marks});
        } finally {
            view.destroy();
        }
    });
});
