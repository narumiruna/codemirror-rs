// node crates/parity-tests/tests/fixtures/lr_bracket_stored_lines.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = mkdtempSync(join(tmpdir(), 'codemirror-lr-stored-brackets.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {bracketMatching, forceParsing, matchBrackets} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {ViewPlugin} = await load('@codemirror/view');
    for (const [mode, prefix, suffix] of [
        ['rust', 'fn f() ¦{¦ /* ', ' */ ¦}¦'],
        ['wast', '¦(¦module (; ', ' ;)¦)¦'],
        ['lezer', '@top Main ¦{¦ /* ', ' */ ¦}¦'],
    ]) {
        const support = (await load('@codemirror/lang-' + mode))[mode]();
        for (const [name, template, options] of [
            ['CR before stored LF', [`${prefix}😀¦\t¦ ¦\r¦`, `¦${suffix}`], {brackets: '\t\r'}],
            ['CR before stored LF, left probes only', [`${prefix}😀¦\t¦ ¦\r¦`, `¦${suffix}`], {brackets: '\t\r', afterCursor: false}],
            ['CRLF inside line content', [`${prefix}😀¦\r¦\n¦${suffix}`], {brackets: '\r\n'}],
            // Forward scan: '(' + emoji + stored LF + content CRLF + stored LF = 7 UTF-16 units.
            ['content CRLF over the limit', [`${prefix}¦(¦😀`, '\r\n', `¦)¦${suffix}`], {maxScanDistance: 6}],
            ['content CRLF at the exact limit', [`${prefix}¦(¦😀`, '\r\n', `¦)¦${suffix}`], {maxScanDistance: 7}],
            ['raw CRLF at the exact limit', `${prefix}¦(¦😀\r\n¦)¦${suffix}`, {maxScanDistance: 4}],
        ]) {
            const structured = Array.isArray(template);
            const parts = (structured ? template.join('\n') : template).split('¦');
            const clean = text => text.replaceAll('¦', '');
            const input = structured ? {separator: '||', lines: template.map(clean)} : {source: clean(template)};
            const source = parts.join('');
            const doc = structured ? Text.of(input.lines) : source;
            const offsets = structured ? null : projectedOffsets(source);
            const byte = pos => offsets ? offsets.byteAt(pos) : Buffer.byteLength(source.slice(0, pos));
            const length = offsets?.units ?? source.length;
            const span = ({from, to}) => [byte(from), byte(to)];
            const encode = hit => hit ? [span(hit.start), hit.end ? span(hit.end) : null, hit.matched] : null;
            const create = config => {
                const matching = bracketMatching(config);
                const plugin = matching.flat(Infinity).find(extension => extension instanceof ViewPlugin);
                assert(plugin);
                const extensions = [support, matching];
                if (structured) extensions.push(EditorState.lineSeparator.of(input.separator));
                const view = {state: EditorState.create({doc, extensions}), dispatch(spec) {
                    this.state = this.state.update(spec).state;
                }};
                assert(forceParsing(view, length, 5000), `${mode}: ${name}`);
                return [view.state, anchor => plugin.create({state: view.state.update({selection: {anchor}}).state})];
            };
            let caret;
            const [, capture] = create({...options, renderMatch(hit) {
                assert.equal(caret, null);
                caret = encode(hit);
                return [];
            }});
            const [state, stock] = create(options);
            let prefixText = '';
            const checks = parts.slice(0, -1).map(part => {
                prefixText += part;
                const pos = structured ? prefixText.length : projectedOffsets(prefixText).units;
                const directions = [-1, 1].map(dir => encode(matchBrackets(state, pos, dir, options)));
                caret = null;
                capture(pos);
                const marks = [];
                for (const it = stock(pos).decorations.iter(); it.value; it.next()) {
                    const kind = it.value.spec.class;
                    assert(kind === 'cm-matchingBracket' || kind === 'cm-nonmatchingBracket');
                    marks.push([...span(it), kind === 'cm-matchingBracket']);
                }
                return [byte(pos), caret, directions, marks];
            });
            console.log(JSON.stringify({mode, name, ...input, options, checks}));
        }
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
