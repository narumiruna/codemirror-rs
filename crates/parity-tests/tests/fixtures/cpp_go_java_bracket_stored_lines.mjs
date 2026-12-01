// node crates/parity-tests/tests/fixtures/cpp_go_java_bracket_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-cpp-go-java-stored-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {bracketMatching, forceParsing, matchBrackets} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    for (const language of ['cpp', 'go', 'java']) {
        const support = (await load(`@codemirror/lang-${language}`))[language]();
        const prologue = language === 'go' ? ['package p'] : [];
        const pairs = {brackets: '\t\r'};
        for (const [name, input, options, probe] of [
            ['content CR before stored LF', [...prologue, '/* é🐙 \t  \r', ' */'], pairs, ['\r', '\n']],
            ['content CRLF inside a stored line', [...prologue, '/* é🐙 \t  \r\n */', ' '], pairs, ['\r', '\n']],
            ['raw CRLF with default brackets', [...prologue, '/* é🐙 (\r\n) */'].join('\n'), {}, ['(', '\n', ')', ' */']],
            ['raw CRLF is not a content CR', [...prologue, '/* é🐙 \t  \r\n */'].join('\n'), pairs, ['\t', '\n', ' */']],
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
            if (separator) assert.equal(state.doc.lines, input.length);
            else assert.equal(source, input.replace(/\r\n/g, '\n'));
            const byte = separator ? pos => Buffer.byteLength(source.slice(0, pos)) : projectedOffsets(input).byteAt;
            const mark = (range, matched) => [byte(range.from), byte(range.to), matched];
            const checks = probe.map(literal => {
                const pos = source.indexOf(literal, source.indexOf('/*'));
                assert(pos >= 0, literal);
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
