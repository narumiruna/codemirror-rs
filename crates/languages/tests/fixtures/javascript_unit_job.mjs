// node crates/languages/tests/fixtures/javascript_unit_job.mjs <local npm archives>
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'javascript-unit-job.'));
const emit = row => console.log(JSON.stringify(row));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {javascriptLanguage, typescriptLanguage, jsxLanguage, tsxLanguage} =
        await load('@codemirror/lang-javascript');
    const {parser: raw} = await load('@lezer/javascript');
    const {EditorState, Text} = await load('@codemirror/state');
    const dialects = [javascriptLanguage, typescriptLanguage, jsxLanguage, tsxLanguage];
    const archives = ['@codemirror/lang-javascript', '@lezer/javascript'].map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    });
    assert.deepEqual(archives.map(([, version]) => version), ['6.2.5', '1.5.7']);
    emit({archives});

    const rows = tree => {
        let depth = 0;
        const result = [];
        tree.iterate({
            enter(node) { result.push([depth++, node.type.id, node.name, node.from, node.to]); },
            leave() { depth--; },
        });
        return result;
    };
    const cases = [
        [0, 'regex and division', [
            'if (flag) /[a/]/u.test(text);',
            'const quotient = count / 2;',
            'function f() { return',
            '  /b+/g.test(text);',
            '}',
        ], '/[a/]/u', 3],
        [0, 'template with astral and lone surrogates', [
            'const s = `a😀\ud800${/[b]/u.test(text)}\udc00z`;',
            'const tail = s?.length;',
        ], '😀', 1],
        [1, 'TS type arguments and a regex argument', [
            'type Pair<T> = [T, T];',
            'const x: Pair<RegExp> = make<RegExp>(/a+/g);',
            'const y = x[0];',
        ], '/a+/g', 2],
        [2, 'JSX expression and text', [
            'const node = <Box title="😀">text{ /a/.test(text) }</Box>;',
            'const y = <b />;',
        ], '😀', 1],
        [3, 'TSX generic arrow followed by JSX', [
            'const id = <T,>(x: T): T => x;',
            'const node = <Box>{id<RegExp>(/a+/u)}</Box>;',
        ], '<T,>', 0],
        [0, 'postfix and prefix after stored and literal breaks', [
            'first++',
            '++second;\r\nthird\r++fourth;',
            'const end = /end/;',
        ], '++second', 1],
        [0, 'accepted newline after return', [
            'function f() { return /a/.test(text); }',
        ], '/a/', 1, {from: 21, insert: '\n'}],
        [3, 'accepted edit changes a generic arrow to a JSX element', [
            'const value = <T,>(value: T) => value;',
        ], '<T', 0, {from: 16, to: 37, insert: '>{/edited/u.source}</T>'}],
        [1, 'competing type and shift at the cutoff', [
            'const x = f<T<U>>(x) / 2;',
        ], '>>', 0, null, true],
        [0, 'strict failure after a regex prefix', [
            'const re = /ok/u;',
            'let missing = ;',
        ], '/ok/', 1],
    ];
    for (const [dialect, name, lines, at, delta, edit, witness = false] of cases) {
        const original = Text.of(lines);
        const views = [false, true].map(strict => {
            const language = dialects[dialect].configure({strict});
            const configured = language.parser;
            let doc = original.toString();
            let before;
            if (edit) {
                const state = EditorState.create({doc: original, extensions: language});
                before = rows(configured.parse(doc));
                doc = state.update({changes: edit}).state.doc.toString();
            }
            const cutoff = doc.indexOf(at) + delta;
            assert(doc.includes(at) && cutoff < doc.length);
            const parse = parser => {
                try {
                    return rows(parser.parse(doc));
                } catch (cause) {
                    const offset = /^No parse at (\d+)$/.exec(cause.message);
                    if (!strict || !(cause instanceof SyntaxError) || !offset) throw cause;
                    return {offset: Number(offset[1])};
                }
            };
            const full = parse(configured);
            assert.deepEqual(full, parse(raw.configure({strict,
                dialect: ['', 'ts', 'jsx', 'ts jsx'][dialect]})));
            const job = configured.startParse(doc);
            job.stopAt(cutoff);
            let stage;
            let error = false;
            try {
                do stage = job.advance(); while (!stage);
            } catch (cause) {
                if (!strict || !(cause instanceof SyntaxError)) throw cause;
                error = true;
            }
            return {strict, before, full, cutoff, stage: error ? null : rows(stage)};
        });
        emit({dialect, name, lines: lines.map(units),
            edit: edit && [edit.from, edit.to ?? edit.from, units(edit.insert)], witness, views});
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
