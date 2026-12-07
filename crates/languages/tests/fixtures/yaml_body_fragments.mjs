// node crates/languages/tests/fixtures/yaml_body_fragments.mjs target/cm-reference/archives
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-body-fragments-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {TreeFragment, Parser} = await load('@lezer/common');
    let calls = [];
    class Body extends Parser {
        createParse(input, fragments, ranges) {
            calls.push({ranges: ranges.map(r => [r.from, r.to]), fragments: fragments.map(f =>
                [f.from + f.offset, f.to + f.offset, f.from, f.to, f.openStart, f.openEnd])});
            return jsonLanguage.parser.startParse(input, fragments, ranges);
        }
    }
    const parser = yamlFrontmatter({content: {parser: new Body()}}).language.parser;
    const source = '---\nmode: a\n---\n["' + 'a'.repeat(130) + '😀' + 'b'.repeat(140) + '"]';
    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    for (const [doc, edits] of [
        [source, [[10, 11, 'b']]], [source, [[10, 11, 'wide']]],
        [source, [[127, 128, 'c']]], [source, [[128, 129, 'c']]],
        [source, [[149, 150, '\ud800']]],
        [source, [[128, 129, 'long'], [260, 261, 'c']]],
        [source, [[3, 4, 'x']]], ['---\nh: a\n---\n{}', [[13, 15, '']]],
    ]) {
        const tree = parser.parse(doc);
        let next = '', tail = 0;
        const changes = edits.map(([fromA, toA, insert]) => {
            next += doc.slice(tail, fromA);
            const fromB = next.length;
            next += insert;
            tail = toA;
            return {fromA, toA, fromB, toB: next.length};
        });
        next += doc.slice(tail);
        calls = [];
        parser.parse(next, TreeFragment.applyChanges(TreeFragment.addTree(tree), changes));
        console.log(JSON.stringify({source: units(doc), edits: edits.map(([a,b,s]) => [a,b,units(s)]), calls}));
    }
} finally { rmSync(scratch, {recursive: true, force: true}); }
