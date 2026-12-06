// node markdown_blank_item_gap.mjs <offline-archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-blank-item-gap-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {parser} = await load('@lezer/markdown');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ensureSyntaxTree} = await load('@codemirror/language');
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const emit = row => console.log(JSON.stringify(row));
    emit({packages: ['@codemirror/lang-markdown', '@lezer/markdown'].map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })});

    function geometry(tree) {
        assert.ok(tree);
        let depth = 0;
        const nodes = [];
        tree.iterate({enter({name, from, to}) { nodes.push([depth++, name, from, to]); },
            leave() { depth--; }});
        return nodes;
    }

    for (const [name, raw, control = false] of [
        ['short padded bullet and first item column', '-  \n\n  *inside*\noutside'],
        ['plus opener and a thematic break', '+     \n\n    ***\n\noutside'],
        ['star opener and nested items with another marker', '*      \n\n     + item\n     + next\n\noutside'],
        ['bare ordered opener', '1.\n\n    body\nafter'],
        ['bare ordered parenthesis opener and a fence', '2)\n \n    ~~~\n    body\n    ~~~\noutside'],
        ['wide ordered opener one column short of item code', '1234)      \n\n         😀\n           *still prose*\n\n    outside'],
        ['tabbed opener and continuation', '-\t\t\n\n\tinside'],
        ['tab crosses the item indent before a bullet', '-  \n\n\t+ child\nafter'],
        ['tab crosses the item indent before an ordered marker', '-  \n\n\t2. child\nafter'],
        ['multiple blank continuations inside a quote', '> -      \n>\n>  \n>     # heading\n> - end'],
        ['quote tab followed by three item spaces', '> -      \n>\t\n>\t   *body*\n>\t   continuation\n>\tdedent'],
        ['nested ordered opener', '- 2.      \n\n     *inside*\n- end'],
        ['empty nested marker after the gap', '-  \n\n    -\n- end'],
        ['two items with blank openers', '-  \n\n    first\n-      \n\n    second'],
        ['link definition and lazy paragraph', '-  \n\n    [id]: /url\n    *body*\nafter'],
        ['bare bullet closes on blank continuation', '-\n\n    body\nafter', true],
        ['one space after ordered marker closes on blank', '1. \n\n    body\nafter', true],
        ['single tab at the wrong opening width', '-\t\n\n    body\nafter', true],
        ['no gap does not close the item', '-  \n    body\nafter', true],
        ['reaches code indent in the item', '1234)      \n\n          😀\n    outside', true],
        ['does not reach the ordered item indent', '1234)      \n\n     outside', true],
        ['missing quote prefix closes the item', '> -      \n\n>     outside', true],
        ['quote tab followed by one space does not reach the item', '> -      \n>\t\n>\t *body*\n>\t continuation\n>\tdedent', true],
        ['quote tab followed by six spaces continues item code', '> -      \n>\t\n>\t      *body*\n>\t      continuation\n>\tdedent', true],
        ['dedented sibling item', '-      \n\n- end', true],
    ]) {
        const doc = Text.of(raw.split('\n'));
        const state = EditorState.create({doc, extensions: markdown({base: commonmarkLanguage})});
        const nodes = geometry(ensureSyntaxTree(state, doc.length, 1000));
        assert.deepEqual(nodes, geometry(parser.parse(raw)), name);
        emit({name, control, raw, nodes});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
