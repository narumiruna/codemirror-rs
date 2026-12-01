// node xml_yaml_explicit_text_lines.mjs <archive-root> > xml_yaml_explicit_text_lines.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'xml_yaml_explicit_text_lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, indentNodeProp, syntaxTree} = await load('@codemirror/language');
    const {xmlLanguage} = await load('@codemirror/lang-xml');
    const {yamlLanguage} = await load('@codemirror/lang-yaml');

    function capture(state) {
        // DocInput supplies one LF between stored lines. Any CR or LF inside
        // a line still occupies its original position in this string.
        const source = state.doc.toString();
        const byteAt = at => {
            assert(at >= 0 && at <= source.length);
            assert(!/[\uDC00-\uDFFF]/.test(source[at] ?? ''), `split surrogate at ${at}`);
            return Buffer.byteLength(source.slice(0, at));
        };
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        state = view.state;
        const tree = syntaxTree(state);
        assert.equal(tree.length, source.length);
        const nodes = [];
        let depth = 0;
        tree.iterate({
            enter(node) { nodes.push([depth++, node.type.id, node.name, byteAt(node.from), byteAt(node.to)]); },
            leave() { depth--; },
        });
        assert(!nodes.some(([, , name]) => name === '⚠'));
        const lines = [];
        for (let number = 1; number <= state.doc.lines; number++) {
            const {from, to, text} = state.doc.line(number);
            const fold = foldable(state, from, to);
            lines.push([byteAt(from), byteAt(to), text, getIndentation(state, from),
                getIndentation(state, to), fold ? [byteAt(fold.from), byteAt(fold.to)] : null]);
        }
        return {nodes, lines};
    }

    for (const {name, language, separator, source, old, insert, configured = false} of [
        {name: 'XML stored lines under the default policy', language: 'xml', separator: null,
            source: ['  <root>é😀\r      <child>\r', '  old\n  content\r\n  text', '  </child>', '</root>'],
            old: 'old', insert: 'changed'},
        {name: 'YAML CR before stored LF', language: 'yaml', separator: '||',
            source: ['# é😀\r', 'root:', '  child: old', ''], old: '\r', insert: ''},
        {name: 'YAML configured indent at the end of a line containing CR', language: 'yaml', separator: '||',
            source: ['root:\r', '  child: "é😀"', ''], old: '\r', insert: '', configured: true},
        {name: 'YAML stored lines under the default policy', language: 'yaml', separator: null,
            source: ['# é😀\rnot a key', 'root:', '  child: old', ''], old: 'old', insert: 'changed'},
        {name: 'YAML content CRLF and LF', language: 'yaml', separator: '||',
            source: ['# é😀\r\nnot a key: old\nroot:', '  child: yes', ''], old: 'old', insert: 'changed'},
    ]) {
        const initial = source.join('\n');
        const at = initial.indexOf(old);
        assert(at >= 0);
        const edit = [Buffer.byteLength(initial.slice(0, at)), Buffer.byteLength(initial.slice(0, at + old.length)), insert];
        let expected;
        for (const strict of [false, true]) {
            const grammar = language === 'xml' ? xmlLanguage : yamlLanguage;
            const props = configured ? [indentNodeProp.add({Stream: cx => cx.lineIndent(cx.node.from) + 11})] : [];
            const extensions = [grammar.configure({strict, props}),
                separator === null ? [] : EditorState.lineSeparator.of(separator)];
            const open = doc => EditorState.create({doc, extensions});
            const state = open(separator === null ? Text.of(source) : source.join(separator));
            assert.deepEqual(state.doc.toJSON(), source);
            const before = capture(state);
            const {state: updated} = state.update({changes: {from: at, to: at + old.length, insert}});
            const after = capture(updated);
            assert.deepEqual(after, capture(open(Text.of(updated.doc.toJSON()))));
            if (strict) assert.deepEqual({before, after}, expected);
            else expected = {before, after};
        }
        console.log(JSON.stringify({name, language, separator, source, edit, configured, ...expected}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
