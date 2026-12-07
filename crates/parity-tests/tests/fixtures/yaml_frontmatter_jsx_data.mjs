// node yaml_frontmatter_jsx_data.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archives');
const root = mkdtempSync(join(tmpdir(), 'frontmatter-jsx-data-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root, {offline: true});
    const {EditorState, Text} = await load('@codemirror/state');
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {javascriptLanguage, jsxLanguage, tsxLanguage} = await load('@codemirror/lang-javascript');
    const header = ['---', 'name: 😀', '---'];
    const body = ['const el = <Panel label="😀" data={1}>text</Panel>;', 'const n = 4; const m = 7;'];
    const sides = [-2, -1, -0.5, '-0', 0, 0.5, 1, 2, 4, 'NaN', '-Infinity', 'Infinity'];
    const tsx = ['const el: T = <Panel label="😀" data={1}>text</Panel>;', body[1]];
    // `cold` marks required native packed lookups. Check each supplied layout
    // against the configured parser instead of requiring a missing layout.
    for (const [mode, content, lines, strict = false, cold] of [
        ['jsx body only', jsxLanguage, body, false, true],
        ['tsx body only', tsxLanguage, tsx, false, true],
        ['jsx strict opener', jsxLanguage, ['  <Panel label="😀" />;', 'const n = 1;'], true, true],
        ['jsx with header', jsxLanguage, [...header, ...body], false, true],
        ['tsx with header', tsxLanguage, [...header, ...tsx], false, true],
        ['tsx fork', tsxLanguage, ['const f = foo < bar > baz; const el = <Panel />;'], false, true],
        ['jsx recovery', jsxLanguage, ['const n = (;', '  <Panel label="😀" />;'], false, false],
        ['ordinary JavaScript', javascriptLanguage, [...header, 'const el = "😀";', body[1]], false, false],
    ]) {
        const state = EditorState.create({doc: Text.of(lines), extensions: [yamlFrontmatter({content: content.configure({strict})})]});
        const type = ({block, line} = {}) => block?.open === '{/*' ? 'X' : block?.open === '/*' ? 'J' : line === '#' ? 'Y' : '-';
        const data = Array.from({length: state.doc.length + 2}, (_, at) => sides.map(side =>
            type(state.languageDataAt('commentTokens', at, Number(side))[0])).join('')).join('');
        if (mode !== 'ordinary JavaScript') assert(data.includes('X'));
        const units = (lines[0] === '---' ? lines.slice(3) : lines).join('\n');
        const direct = content.configure({strict}).parser.parse(units);
        const names = Array.from({length: units.length + 2}, (_, pos) =>
            [-1, 0, 1].map(side => direct.resolve(pos, side).name));
        console.log(JSON.stringify({mode, strict, sides, names, lines: lines.map(line => line.split('').map(c => c.charCodeAt(0))), data, cold}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
