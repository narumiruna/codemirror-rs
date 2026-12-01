// Replay CodeText and mounted JSON ranges from the pinned Markdown packages.
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'markdown-indented-code-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await load('@codemirror/state');
    const {syntaxTree} = await load('@codemirror/language');
    const {markdown, commonmarkLanguage, markdownLanguage} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const packages = [
        '@codemirror/lang-markdown', '@lezer/markdown', '@codemirror/lang-json', '@lezer/json'
    ].map(packageName => {
        const {name, version, integrity, commit} = pins.get(packageName);
        return {name, version, integrity, commit};
    });
    console.log(JSON.stringify({packages}));
    for (const [name, source, dialect = 'commonmark'] of [
        ['top-level blank line', '    [1,\n       \n    2]\n'],
        ['spaces on a blank quoted line', '>     [1,\n>       \n>     2]\n'],
        ['blank line inside a quoted list item', '> -     ["🐈",\r\n>         \r\n>       2]\r\n\r\n> after'],
        ['tabs on a blank quote inside a list', '- >     ["猫",\r\n  > \t\t  \r\n  >     4]\r\n- next', 'extended'],
        ['consecutive blank lines in nested quotes', '> >     [1,\n> >       \n> >  \n> >\n> >     2]\n'],
        ['literal greater-than sign and trailing spaces in code', '>     [1,\n>     >  \n>     2]\n'],
        ['trailing blank lines are outside the block', '>     [1]\n>       \n>\n> prose'],
    ]) {
        const {byteAt} = projectedOffsets(source);
        const base = dialect === 'extended' ? markdownLanguage : commonmarkLanguage;
        const state = EditorState.create({doc: source, extensions: markdown({base, defaultCodeLanguage: jsonLanguage})});
        const nodes = [];
        syntaxTree(state).iterate({enter({name, from, to}) {
            if (name === 'CodeBlock' || name === 'CodeText') nodes.push([name, byteAt(from), byteAt(to)]);
        }});
        const regions = jsonLanguage.findRegions(state).map(({from, to}) => [byteAt(from), byteAt(to)]);
        console.log(JSON.stringify({name, source, dialect, nodes, regions}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
