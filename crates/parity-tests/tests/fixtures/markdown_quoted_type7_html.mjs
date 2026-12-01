// Run with Node 22.14+ and a directory of pinned npm archives.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectInput, projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-quoted-type7-html-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await load('@codemirror/state');
    const {foldable, syntaxTree} = await load('@codemirror/language');
    const {markdown, commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const {html} = await load('@codemirror/lang-html');
    const packages = [
        '@codemirror/lang-markdown', '@lezer/markdown', '@codemirror/lang-html', '@lezer/html',
        '@codemirror/state', '@codemirror/language',
    ].map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));

    const htmlTagLanguage = html({matchClosingTags: false});
    const start = (source, extended) => EditorState.create({doc: source, extensions: markdown({
        base: extended ? markdownLanguage : commonmarkLanguage, htmlTagLanguage,
    })});
    function record(name, source, state, extended = false, edit = null) {
        const {byteAt} = projectedOffsets(source);
        const nodes = [];
        syntaxTree(state).iterate({enter({name, from, to}) {
            nodes.push([name, byteAt(from), byteAt(to)]);
        }});
        const regions = htmlTagLanguage.language.findRegions(state).map(({from, to}) => [byteAt(from), byteAt(to)]);
        const folds = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            folds.push(fold ? [byteAt(fold.from), byteAt(fold.to)] : null);
        }
        console.log(JSON.stringify({name, source, extended, edit, nodes, regions, folds}));
    }

    for (const [name, source, extended = false] of [
        ['custom tag and nested HTML fold', '> <my-widget>\n>   <section>\n>\n>   猫 😀\n>   </section>\n> </my-widget>'],
        ['closing tag starts the block', '> </span> \n> \t\n> # still HTML', true],
        ['tag attributes and several quoted blank lines', '> <SpAn data-label=\'é 😀\' aria-live="on" disabled value=ok>\n>\n> \t\n> **still HTML**'],
        ['closing raw text tag can start a tag-only block', '> </script>\n>\n> # still HTML'],
        ['nested quotes with CRLF', '> > <x-box>\r\n> >\r\n> > 猫\r\n> > </x-box>\r\n\r\n# Outside'],
        ['quote inside a list item', '- > <span>\n  >\n  > **still HTML**\n- next', true],
        ['blank quote at EOF', '> <span>\n> text\n>'],
        ['real blank line ends the block', '> <span>\n>\n \t\n> # Markdown'],
        ['missing inner quote ends the block', '> > <span>\n> >\n> # Markdown'],
        ['top-level blank line ends the block', '<span>\n\n# Markdown'],
        ['tag with other text on its opener is inline', '> <span> text\n>\n> **Markdown**'],
        ['script end tag still ends the block', '> <script data-id="x">\n> \n> </script>\n>\n> # Markdown'],
        ['case-insensitive style end tag still ends the block', '> <STYLE>\n> </style>\n>\n> # Markdown'],
        ['ending a comment still ends the block', '> <!-- comment -->\n>\n> # Markdown'],
        ['block tag keeps its existing behavior', '> <div>\n>\n> # still HTML'],
        ['block tag with extra space after the blank quote prefix', '> <div>\n>   \n> # still HTML'],
    ]) record(name, source, start(source, extended), extended);

    let source = '# Keep\r\n\r\n> <span>\r\n> <section>\r\n\r\n>   猫 😀\r\n> </section>\r\n> </span>\r\n\r\n# After';
    let state = start(source, false);
    record('unquoted blank line before edit', source, state);
    const at = state.doc.toString().indexOf('\n\n>   猫') + 1;
    for (const [name, width, insert] of [
        ['add quote marker to join the HTML block', 0, '>'],
        ['remove quote marker to split it again', 1, ''],
    ]) {
        const {byteAt} = projectedOffsets(source);
        const edit = [byteAt(at), byteAt(at + width), insert];
        const transaction = state.update({changes: {from: at, to: at + width, insert}});
        source = projectInput(source, transaction);
        state = transaction.state;
        record(name, source, state, false, edit);
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
