// node lezer_utf16_indent.mjs <local-archive-root> > lezer_utf16_indent.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'lezer-utf16-indent-'));
const units = text => Array.from({length: text.length}, (_, i) => text.charCodeAt(i));

try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {EditorState, Text} = await load('@codemirror/state');
    const {forceParsing, getIndentation, IndentContext, indentNodeProp, indentUnit} = await load('@codemirror/language');
    const {lezerLanguage: lezer} = await load('@codemirror/lang-lezer');
    const {insertNewlineAndIndent} = await load('@codemirror/commands');
    const configured = lezer.configure({props: [indentNodeProp.add({
        Grammar: () => 19,
        Body: cx => cx.continue() + cx.baseIndent + 9,
        ParenExpression: () => null,
        InlineRule: cx => cx.node.from + cx.pos + cx.textAfter.length,
    })]});
    for (const [name, lines, splits = [], useConfigured = false, enter = null] of [
        ['aligned delimiters', ['\t@top Main { (  "🦀"', 'name', '  )', '  }'], ['(  ', ['  )', 0], ['  )', 2], '🦀']],
        ['class, inline rule and body brackets', ['@tokens {', '  number { @digit+', '    ("." @digit+)?', '  }', '}', 'term[', '    @name=thing', '] { inline {', '"x"', '  }', '}']],
        ['skipped siblings and unaligned tabs', ['  @top Main { /* comment', ' continued */ (\t/* skipped */  "a"', '  @digit', '  )', '}']],
        ['stored CR and LF content', ['\t@top Main { (  "🦀\\\ud800"\r', '  "x"\n  "y"\r', '\r\t )\n  }'], ['🦀', ['\r\t )', 0], ['\n  }', 1], '"y"']],
        ['incomplete nested bodies', ['  @top Main {', '    inline {', '      ( "x"', '  '], ['( ', '"x"']],
        ['incomplete declaration before trailing spaces', ['@tokens {', '  word { (', ' ', '']],
        ['configured strategies', ['  @top Main {', '    inline { "🦀"', '      ("a")', '    }', '  }'], ['🦀', '"a"'], true],
        ['whitespace gap split', ['  @top Main { (  ) }'], ['( ', '(  '], false, '( '],
        ['empty input', ['']],
    ]) {
        const doc = Text.of(lines);
        const source = doc.toString();
        const offset = spec => {
            const [marker, delta] = Array.isArray(spec) ? spec : [spec, spec === '🦀' ? 1 : spec.length];
            const at = source.indexOf(marker);
            assert(at >= 0, `${name}: missing ${JSON.stringify(marker)}`);
            return at + delta;
        };
        const view = {
            state: EditorState.create({doc, selection: {anchor: enter === null ? 0 : offset(enter)}, extensions: [
                EditorState.tabSize.of(8), EditorState.lineSeparator.of('::'), indentUnit.of('   '),
                useConfigured ? configured : lezer,
            ]}),
            dispatch(tr) { view.state = tr.state; },
        };
        assert(forceParsing(view, doc.length, 5000));
        const state = view.state;
        const columns = Array.from({length: doc.length + 1}, (_, pos) => getIndentation(state, pos));
        const queries = splits.flatMap(marker => {
            const pos = offset(marker);
            return [false, true].map(simulateDoubleBreak => [pos, simulateDoubleBreak,
                getIndentation(new IndentContext(state, {simulateBreak: pos, simulateDoubleBreak}), pos)]);
        });
        const reference = new IndentContext(state, {overrideIndentation: from => from === 0 ? 11 : -1});
        const overridden = doc.toJSON().map((_, i) => getIndentation(reference, doc.line(i + 1).from));
        let newline = null;
        if (enter !== null) {
            assert(insertNewlineAndIndent(view));
            newline = {at: offset(enter), lines: view.state.doc.toJSON().map(units), head: view.state.selection.main.head};
        }
        console.log(JSON.stringify({name, lines: lines.map(units), configured: useConfigured, columns, queries, overridden, newline}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
