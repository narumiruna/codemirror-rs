// Run with Node 22.14+ and the directory containing the pinned npm archives.
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-html-overlay-folds-')));
const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
const emit = row => console.log(JSON.stringify(row));
try {
    const {markdown} = await load('@codemirror/lang-markdown');
    const {foldable} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    emit({packages: ['@codemirror/lang-markdown', '@lezer/markdown', '@codemirror/lang-html', '@lezer/html', '@codemirror/language', '@codemirror/state']
        .map(key => {
            const {name, version, integrity, commit} = pins.get(key);
            return {name, version, integrity, commit};
        })});

    for (const [name, source, htmlFence = false] of [
        ['nested HTML inside a Markdown block', '<div>\n <section>\n  text\n </section>\n</div>'],
        ['HTML in a CRLF quote with UTF-8 text', '> <div>\r\n>   <section lang="猫">\r\n>     😀\r\n>   </section>\r\n> </div>'],
        ['a close tag immediately follows the quote markup', '> <div>\n> <section>\n>猫\n></section>\n></div>'],
        ['HTML in a list item', '- <div>\n    <section>body\n      text\n    </section>\n  </div>'],
        ['outer Markdown fold wins on the same line', '<div><section>\ncat\n</section></div>\n\nplain'],
        ['inline HTML is not one spanning mount', 'Hello <span>\nworld\n</span>'],
        ['HTML-looking text inside an unmounted fence', '```\n<div>\n text\n</div>\n```'],
        ['configured HTML parser in a quoted fence', '> ```html\n> <div>\n>  猫\n> </div>\n> ```', true],
        ['heading fold still starts at the end of the heading', '# 猫\n\n<div>\n  <section>\n    text\n  </section>\n</div>\n\n# Other'],
    ]) {
        const separator = source.includes('\r\n') ? '\r\n' : '\n';
        const state = EditorState.create({doc: source, extensions: [
            EditorState.lineSeparator.of(separator),
            markdown({defaultCodeLanguage: htmlFence ? htmlLanguage : undefined}),
        ]});
        const byteAt = at => Buffer.byteLength(state.sliceDoc(0, at));
        const folds = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to} = state.doc.line(number);
            const fold = foldable(state, from, to);
            folds.push(fold ? [byteAt(fold.from), byteAt(fold.to)] : null);
        }
        emit({name, source, htmlFence, folds});
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
