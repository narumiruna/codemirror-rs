// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const cases = [
    ['script', '<main>\r\n  <script>\r\nconst icon = `😀\r\n literal\r\n`;\r\n/* comment\r\n    preserve this\r\n*/\r\nfunction f() {\r\nreturn 1;\r\n}\r\n\r\n</script>\r\n</main>'],
    ['typescript', '<main>\n  <script lang="ts">\nlet value: number = 2;\n\n</script>\n</main>'],
    ['event', `<main>\n  <p onclick='\n/* comment\n   preserve this\n*/\n\nlog("😀");\n  '>click</p>\n</main>`],
    ['closing text after script', '<main>\n  <script>\n    f();\n </script>\n</main>'],
    ['data script', '<main>\n  <script type="application/json">\n{\n"emoji": "😀"\n}\n\n</script>\n</main>'],
    ['raw script without a mount', '<main>\n  <script type="text/plain">\n  /* not a JavaScript comment\n     indent this\n  */\n</script>\n</main>'],
];

const scratch = mkdtempSync(join(tmpdir(), 'html-script-indentation.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html} = await load('@codemirror/lang-html');
    const {angular} = await load('@codemirror/lang-angular');
    const {jinja} = await load('@codemirror/lang-jinja');
    const {liquid} = await load('@codemirror/lang-liquid');
    const {php} = await load('@codemirror/lang-php');
    const {vue} = await load('@codemirror/lang-vue');
    const {getIndentation} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    for (const [name, source] of cases) {
        const {byteAt} = projectedOffsets(source);
        const observe = support => {
            const state = EditorState.create({doc: source, extensions: support()});
            return Array.from({length: state.doc.lines}, (_, i) => {
                const {from} = state.doc.line(i + 1);
                return [byteAt(from), getIndentation(state, from)];
            });
        };
        const indents = observe(html);
        for (const support of [angular, vue, jinja, liquid, php]) {
            assert.deepEqual(observe(support), indents, `${name}: ${support.name}`);
        }
        console.log(JSON.stringify({name, source, indents}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
