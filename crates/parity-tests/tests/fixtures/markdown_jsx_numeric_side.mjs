// node crates/parity-tests/tests/fixtures/markdown_jsx_numeric_side.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the offline npm archives');
const root = mkdtempSync(join(tmpdir(), 'markdown-jsx-side-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {jsxLanguage, tsxLanguage} = await load('@codemirror/lang-javascript');
    const sides = [-2, -1, -0.5, '-0', 0, 0.5, 1, 2, 4, 'NaN', '-Infinity', 'Infinity'];
    const cases = [
        ['flat', jsxLanguage, ['```jsx', 'const node = <One><Two a="😀" /></One>;', 'const n = 0;', '```']],
        ['wide JSX mount', jsxLanguage, ['```jsx', '<One>{' + ' '.repeat(1200) + '10}</One>;', '```']],
        ['quoted', jsxLanguage, ['> ```jsx', '> const node = <One>😀', '> text</One>;', '> ```']],
        ['indented', tsxLanguage, ['    const n: unknown = <One>😀', '    text</One>;', '    0;']],
    ];
    for (const [name, language, lines] of cases) {
        const content = language.configure({strict: true});
        const state = EditorState.create({doc: Text.of(lines), extensions: [EditorState.lineSeparator.of('::'),
            markdown({completeHTMLTags: false, codeLanguages: () => content, defaultCodeLanguage: content})]});
        const data = Array.from({length: state.doc.length + 2}, (_, at) => sides.map(side => {
            const rows = state.languageDataAt('commentTokens', at, Number(side));
            return rows[0]?.block?.open === '{/*' ? 'X' : rows[0]?.block?.open === '/*' ? 'J' :
                rows[0]?.block?.open === '<!--' ? 'M' : '?';
        }).join('')).join('');
        assert(data.includes('X') && data.includes('J') && data.includes('M') && !data.includes('?'));
        console.log(JSON.stringify({name, tsx: language === tsxLanguage, sides,
            lines: lines.map(line => line.split('').map(ch => ch.charCodeAt(0))), data}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
