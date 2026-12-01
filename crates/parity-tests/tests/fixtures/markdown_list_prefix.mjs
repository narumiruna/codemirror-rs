// Replay Markdown list container ranges from the pinned parsers.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';
import {projectedOffsets} from './editor_line_offsets.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-list-prefix-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const packages = ['@codemirror/lang-markdown', '@lezer/markdown'].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));
    for (const [name, source, dialect = 'commonmark'] of [
        ['indented bullet list', '  - 猫\n   - two\n- three'],
        ['indented ordered list', '   9. 猫\r\n  10. two\r\n11. three'],
        ['indented list in a blockquote', '>   - 猫\r>    - two\r> - three'],
        ['list in a continuation with hanging indent', '- parent\n\n    - child\n   - sibling\n- next'],
        ['list on the same line as its parent marker', '-   - child\n    - sibling'],
        ['tab after quote marker', '>\t- 猫\r\n>\t- two'],
        ['ordered marker after a quote and tab', '>\t9. one\n>\t10. two'],
        ['tab in an indented quote', '  >\t* A\n  >\t* B'],
        ['tabs after nested quote markers', '>\t>\t- A\n>\t>\t- B'],
        ['a tabbed quote inside a list item', '- >\t* A\n  >\t* B\n- C'],
        ['blank list item after a quote and tab', '>\t- \n>\t- z'],
        ['a new quoted list changes the bullet style', '>\t- A\n>\t* B'],
        ['space before a tab at the base of a quote', '>  \t- deep'],
        ['a new list changes the bullet style', '  - a\n  + b\n   + c'],
        ['extended task list', '   - [x] 猫\n - [ ] two', 'extended'],
        ['indented code is not a list', '    - literal\n\n- list'],
    ]) {
        const {byteAt} = projectedOffsets(source);
        const parser = (dialect === 'extended' ? markdownLanguage : commonmarkLanguage).parser;
        const nodes = [];
        parser.parse(source.replace(/\r\n?/g, '\n')).iterate({enter({name, from, to}) {
            nodes.push(`${name}:${byteAt(from)}..${byteAt(to)}`);
        }});
        console.log(JSON.stringify([name, dialect, source, nodes.join(' ')]));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
