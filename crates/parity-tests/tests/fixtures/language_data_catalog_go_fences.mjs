// node crates/parity-tests/tests/fixtures/language_data_catalog_go_fences.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'catalog-go-fences-')));
try {
    const modules = pinnedModules(resolve(process.argv[2]), root);
    const {EditorState} = await modules.load('@codemirror/state');
    const {LanguageDescription, ensureSyntaxTree, syntaxTree} = await modules.load('@codemirror/language');
    const {languages} = await modules.load('@codemirror/language-data');
    const {markdown} = await modules.load('@codemirror/lang-markdown');
    const {goLanguage} = await modules.load('@codemirror/lang-go');
    const {rustLanguage} = await modules.load('@codemirror/lang-rust');
    const go = LanguageDescription.matchFilename(languages, 'main.go');
    const load = go.load.bind(go);
    const requests = [];
    go.load = () => {
        const attempt = load();
        requests.push(attempt);
        return attempt;
    };

    const extensions = [markdown({codeLanguages: languages, defaultCodeLanguage: rustLanguage}),
        goLanguage.data.of({fenceProbe: 'go-only'})];
    const source = '# 😀\r\n\r\n> ```gO\t example\r\n> package p\r\n> // α\r\n> ```\r\n\r\n```Go\nvar word = "😀"\n```\n\n```unknown\rfn main() {}\r```\r';
    const record = (step, state, raw = source) => {
        const {byteAt} = projectedOffsets(raw);
        const doc = state.doc.toString();
        const positions = [/package p(?:kg)?/, /\/\/ α/, /var word = "😀"/, /fn main/, /example/].flatMap(pattern => {
            const match = pattern.exec(doc);
            assert(match, pattern);
            return [match.index, match.index + 1, match.index + match[0].length];
        });
        const regions = language => language.findRegions(state).map(({from, to}) => [byteAt(from), byteAt(to)]);
        return {step, go: regions(goLanguage), rust: regions(rustLanguage), probes: positions.map(at => [byteAt(at),
            ...[-1, 1].map(side => [goLanguage.isActiveAt(state, at, side),
                state.languageDataAt('fenceProbe', at, side),
                state.languageDataAt('commentTokens', at, side).map(({line, block}) => [line ?? null, block ? [block.open, block.close] : null]),
                state.languageDataAt('autocomplete', at, side).length])])};
    };

    const cold = EditorState.create({doc: source, extensions});
    const original = syntaxTree(cold);
    assert.equal(requests.length, 2);
    assert.equal(requests[0], requests[1]);
    assert(!go.support);
    const before = record('pending', cold);
    assert.deepEqual(before.go, []);
    assert.equal(before.rust.length, 1);
    const support = await requests[0];
    assert.equal(support.language, goLanguage);
    assert.equal(go.support, support);
    assert.equal(syntaxTree(cold), original);
    const settled = record('settled', cold);
    assert.deepEqual({...settled, step: before.step}, before);

    const staged = ensureSyntaxTree(cold, cold.doc.length, 1000);
    assert(staged && staged !== original);
    assert.equal(syntaxTree(cold), original);
    const published = cold.update({}).state;
    assert.equal(syntaxTree(published), staged);
    const publishedRecord = record('published', published);
    assert.equal(publishedRecord.go.length, 3);
    assert(publishedRecord.probes.some(([, probe]) => probe[1].includes('go-only')));
    const editAt = published.doc.toString().indexOf('package p') + 'package p'.length;
    const edit = published.update({changes: {from: editAt, insert: 'kg'}});
    const editedSource = projectInput(source, edit);
    const byte = projectedOffsets(source).byteAt(editAt);
    const change = [byte, byte, 'kg'];
    const edited = edit.state;
    const editRecord = record('edited', edited, editedSource);
    assert.notDeepEqual(editRecord.go, publishedRecord.go);
    const retained = record('retained', published);
    assert.deepEqual({...retained, step: publishedRecord.step}, publishedRecord);
    const recreated = record('recreated', EditorState.create({doc: editedSource, extensions}), editedSource);
    assert.deepEqual({...recreated, step: editRecord.step}, editRecord);
    assert.equal(requests.length, 2);
    console.log(JSON.stringify({source, change}));
    for (const row of [before, publishedRecord, editRecord]) console.log(JSON.stringify(row));
} finally {
    rmSync(root, {recursive: true, force: true});
}
