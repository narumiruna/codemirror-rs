// node yaml_frontmatter_rust_quotes.mjs <archive-root> > yaml_frontmatter_rust_quotes.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'yaml-rust-quotes-'));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
    const {rustLanguage} = await load('@codemirror/lang-rust');
    const {EditorState} = await load('@codemirror/state');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    console.log(JSON.stringify({packages: ['@codemirror/lang-yaml', '@codemirror/lang-rust', '@codemirror/autocomplete'].map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    })}));
    const sourceHeader = '---\r\nname: 舟😀\r---\r\n';
    const extension = yamlFrontmatter({content: rustLanguage});
    for (const [name, template, repeat = 1] of [
        ['inside regular string', sourceHeader + 'fn f() { let s = "😀| "; }'],
        ['before parsed opener', sourceHeader + 'fn f() { let s = |"字"; }'],
        ['inside raw byte string', sourceHeader + 'fn f() { let s = br"雪| "; }'],
        ['raw hash delimiter', sourceHeader + 'fn f() { let s = r#"字 | "#; }'],
        ['outside a parsed literal', sourceHeader + 'fn f() { let s = "字" |; }'],
        ['skip a tracked closer', sourceHeader + 'fn f() { let s = r|; }', 2],
        ['without front matter', 'fn f() { let s = "😀| "; }'],
        ['header remains independent', '---\r\nname: |\r---\r\nfn f() {}'],
    ]) {
        assert.equal(template.split('|').length, 2);
        const source = template.replace('|', '');
        let raw = source;
        const start = template.slice(0, template.indexOf('|')).replace(/\r\n|\r/g, '\n').length;
        const at = projectedOffsets(raw).byteAt(start);
        let state = EditorState.create({doc: raw, selection: {anchor: start}, extensions: [extension, closeBrackets()]});
        const steps = [];
        for (let i = 0; i < repeat; i++) {
            const result = insertBracket(state, '"');
            const anchor = state.selection.main.anchor;
            const accepted = result ?? state.update({changes: {from: anchor, insert: '"'}, selection: {anchor: anchor + 1}});
            raw = projectInput(raw, accepted);
            state = accepted.state;
            steps.push({handled: !!result, raw, head: projectedOffsets(raw).byteAt(state.selection.main.head)});
        }
        console.log(JSON.stringify({name, source, at, steps}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
