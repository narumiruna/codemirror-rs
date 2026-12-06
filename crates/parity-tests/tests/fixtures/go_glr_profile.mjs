// node go_glr_profile.mjs <local-archive-root> > go_glr_profile.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'go-glr-profile-'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Fail before the loader can download a missing archive.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {parser: bare} = await load('@lezer/go');
    const {goLanguage: stock} = await load('@codemirror/lang-go');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, indentUnit, matchBrackets} = await load('@codemirror/language');
    const strict = stock.configure({strict: true});
    const create = (doc, language) => EditorState.create({doc, extensions: [language, indentUnit.of('  ')]});
    const emit = row => console.log(JSON.stringify(row));
    function rows(tree, byteAt) {
        const out = [];
        let depth = 0;
        tree.iterate({
            enter(node) {
                assert(!node.type.isError);
                out.push([depth++, node.type.id, byteAt(node.from), byteAt(node.to)]);
            },
            leave() { depth--; },
        });
        return out;
    }
    function raw(source) {
        const byteAt = at => Buffer.byteLength(source.slice(0, at));
        const expected = rows(bare.parse(source), byteAt);
        for (const language of [stock, strict]) {
            assert.deepEqual(rows(language.parser.parse(source), byteAt), expected);
        }
        return expected;
    }
    function editor(source, state) {
        const {byteAt} = projectedOffsets(source);
        const tree = ensureSyntaxTree(state, state.doc.length, 1000);
        assert.equal(tree.length, state.doc.length);
        return rows(tree, byteAt);
    }
    const nest = (stem, n, arg) => stem.repeat(n) + arg + ')'.repeat(n);
    const id = n => `package p\nfunc id[T any](x T) T { return x }\nfunc f() {\n _ = ${nest('id[int](', n, '0')}\n}\nvar tail = 1\n`;
    for (const [name, source] of [
        ['minimal work', `var v=${nest('f[T](', 3, '0')}\n`],
        ...[5, 6, 7, 8, 12].map(depth => [`${depth} nested generic calls`, `var v=${nest('f[T](', depth, '0')}\n`]),
        ...[12, 13].map(depth => [`${depth} nested calls at EOF`, `var v=${nest('f[T](', depth, '')}`]),
        ['16 nested generic calls', `var v=${nest('f[T](', 16, '0')}\n`],
        ['26 nested calls in a complete Go file', `package p;type T=int;func f[T any](x T)T{return x};var v=${nest('f[T](', 26, '0')}`],
        ['12 nested calls after a CRLF comment', `/*é😀*/\r\nvar result=${nest('f[T](', 12, '0')}\n`],
        ['12 nested calls with two type arguments', `var result=${nest('f[T,U](', 12, 'x')}\n`],
        ['114-byte live frontier', id(4)],
        ['older branch case', `func f() { ${nest('A[T](', 4, 'x')} }\n`],
        ['older work case', `func f() { ${'A['.repeat(8)}T${']'.repeat(8)}(x) }\n`],
    ]) {
        const expected = raw(source);
        for (const language of [stock, strict]) assert.deepEqual(editor(source, create(source, language)), expected);
        emit({name, source, rows: expected});
    }
    const service = (source, state) => {
        const {byteAt} = projectedOffsets(source);
        const line = state.doc.line(4), inside = state.doc.line(5);
        const fold = foldable(state, line.from, line.to);
        const bracketAt = state.doc.toString().indexOf('(id[int]') + 1;
        const hit = matchBrackets(state, bracketAt - 1, 1);
        const span = range => [byteAt(range.from), byteAt(range.to)];
        assert(fold && hit?.matched);
        return {rows: editor(source, state), indent: [byteAt(inside.from), getIndentation(state, inside.from)],
            fold: [...span(line), span(fold)], bracket: [byteAt(bracketAt), span(hit.start), span(hit.end)]};
    };
    const source = ('// π😀\n' + id(2)).replaceAll('\n', '\r\n');
    const state = create(source, stock);
    const at = state.doc.toString().indexOf('(0)') + 1;
    const insert = nest('id[int](', 2, '0');
    const tx = state.update({changes: {from: at, to: at + 1, insert}});
    const after = projectInput(source, tx);
    const before = service(source, state), next = service(after, tx.state);
    assert.deepEqual(service(source, create(source, strict)), before);
    assert.deepEqual(service(after, create(after, strict)), next);
    const {byteAt} = projectedOffsets(source);
    emit({name: 'service edit', source, after, edit: [byteAt(at), byteAt(at + 1), insert], before, next,
        rawAfter: raw(after)});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
