// node crates/parity-tests/tests/fixtures/xml_yaml_bracket_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-xml-yaml-stored-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {bracketMatching, forceParsing, matchBrackets} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    for (const [language, open, close, syntaxProbes] of [
        ['xml', '<x>é🐙', '</x>', ['x', ['</x>', 2], ['</x>', 3]]],
        ['yaml', 'x: ["é🐙', '", 1]', ['[', ']']],
    ]) {
        const support = (await load(`@codemirror/lang-${language}`))[language]();
        const pairs = {brackets: '\t\r'};
        for (const [name, input, options, probes] of [
            ['content CR before stored LF', [`${open} \t  \r`, ` ${close}`], pairs, [...syntaxProbes, '\t', '\r', '\n']],
            ['content CRLF inside a stored line', [`${open} \t  \r\n ${close}`, ' '], pairs, [...syntaxProbes, '\t', '\r', '\n']],
            ['raw CRLF is not a content CR', `${open} \t  \r\n ${close}`, pairs, ['\t', '\n']],
            ['default pair across a raw CRLF', `${open}(\r\n)${close}`, {}, ['(', '\n', ')', close]],
            ['content CRLF exceeds the cutoff', [`${open}(`, '\r\n', ` )${close}`], {maxScanDistance: 4}, ['(']],
            ['content CRLF fits at the exact limit', [`${open}(`, '\r\n', ` )${close}`], {maxScanDistance: 5}, ['(']],
            ['raw CRLF fits at the shorter limit', `${open}(\n\r\n\n )${close}`, {maxScanDistance: 4}, ['(']],
        ]) {
            const matching = bracketMatching(options);
            const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
            assert(plugin);
            const separator = typeof input === 'string' ? null : '||';
            const extensions = separator ? [support, matching, EditorState.lineSeparator.of(separator)] : [support, matching];
            const state = EditorState.create({doc: separator ? Text.of(input) : input, extensions});
            const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, state.doc.length, 5000));
            const source = state.doc.toString();
            const byte = separator ? pos => Buffer.byteLength(source.slice(0, pos)) : projectedOffsets(input).byteAt;
            const mark = (range, matched) => [byte(range.from), byte(range.to), matched];
            const checks = probes.map(probe => {
                const [literal, offset] = typeof probe === 'string' ? [probe, 0] : probe;
                const start = source.indexOf(literal);
                assert(start >= 0, literal);
                const pos = start + offset;
                const at = view.state.update({selection: {anchor: pos}}).state;
                const marks = [];
                for (const it = plugin.create({state: at}).decorations.iter(); it.value; it.next()) {
                    marks.push(mark(it, it.value.spec.class === 'cm-matchingBracket'));
                }
                const directions = [-1, 1].map(dir => {
                    const hit = matchBrackets(at, pos, dir, options);
                    return hit ? [mark(hit.start, hit.matched), hit.end ? mark(hit.end, hit.matched) : null] : null;
                });
                return [byte(pos), marks, directions];
            });
            console.log(JSON.stringify({language, name, input, separator, options, checks}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
