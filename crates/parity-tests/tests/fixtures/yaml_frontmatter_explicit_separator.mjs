// node crates/parity-tests/tests/fixtures/yaml_frontmatter_explicit_separator.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'yaml-frontmatter-explicit-separator.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState} = await load('@codemirror/state');
    const {foldable, getIndentation, IndentContext} = await load('@codemirror/language');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const [json, yaml] = [jsonLanguage, yamlLanguage].map(content => yamlFrontmatter({content}));

    function capture(language, source, queries, separator) {
        // Native Text stores LF/CRLF as breaks, with other CR bytes retained.
        // Recreate this same source under each CodeMirror editor line policy.
        const doc = separator ? source.replace(/\r?\n/g, separator) : source;
        const state = EditorState.create({doc, extensions: [language,
            separator ? EditorState.lineSeparator.of(separator) : []]});
        const {byteAt, units} = projectedOffsets(source);
        assert.equal(state.doc.length, units);
        const indent = queries.map(search => {
            const at = state.doc.toString().indexOf(search);
            assert(at >= 0, search);
            const simulated = new IndentContext(state, {simulateBreak: at, simulateDoubleBreak: true});
            return [byteAt(at), getIndentation(state, at), getIndentation(simulated, at)];
        });
        const folds = [];
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            const fold = foldable(state, from, to);
            folds.push([byteAt(from), byteAt(to), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return {indent, folds};
    }

    function snapshot(source, queries, separator) {
        const result = capture(json, source, queries, separator);
        assert.deepEqual(capture(yaml, source, queries, separator), result);
        return result;
    }

    for (const [name, source, queries, old, inserted] of [
        ['flow map', '---\r\n名: {\r  a: yes,\r\n  b: no\n}\r\n---\n[]', ['a: yes', '  b:', '}'], '名', '🍐'],
        ['flow sequence', '---\n名: [\r  "😀",\n b\n]\n---\n[]', ['"😀"', ' b', ']\n'], '名', 'more'],
        ['block mapping', '---\n名:\r  nested: value\n  next: value\n---\n[]', ['nested', 'ted:', '  next:'], '名', 'key'],
        ['block scalar', '---\n名: |\r  one\n  two\n---\n[]', ['one', '  two'], '名', '字😀'],
        ['quoted scalar', '---\n名: "abc\rdef"\n---\n[]', ['abc', 'def'], '名', 'key'],
        ['edit replaces a literal CR with an editor break', '---\n名: |\r  one\n  two\n---\n[]', ['one', '  two'], '\r', '\n'],
        ['no literal CR', '---\r\n名: {\r\n  a: yes,\n  b: no\n}\r\n---\n[]', ['a: yes', '  b:', '}'], '名', 'plain'],
    ]) {
        const editAt = source.indexOf(old);
        const edit = [Buffer.byteLength(source.slice(0, editAt)),
            Buffer.byteLength(source.slice(0, editAt + old.length)), inserted];
        const edited = source.replace(old, inserted);
        console.log(JSON.stringify({name, source, edited, edit, default: snapshot(source, queries, null),
            explicit: snapshot(source, queries, '::'), editedExplicit: snapshot(edited, queries, '::'),
            editedDefault: snapshot(edited, queries, null)}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
