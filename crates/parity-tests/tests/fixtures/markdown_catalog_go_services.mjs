// node crates/parity-tests/tests/fixtures/markdown_catalog_go_services.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets, projectInput} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-catalog-go-services-')));
try {
    const {load, pins} = pinnedModules(resolve(process.argv[2]), root);
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {goLanguage} = await load('@codemirror/lang-go');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, matchBrackets, syntaxTree} =
        await load('@codemirror/language');
    const description = languages.find(entry => entry.name === 'Go');
    const source = '# 😀\r\n\r\n> ```Go\r\n> package p\r\n> func f() {\r\n>   println("界")\r\n> }\r\n> ```\r\n';
    const extensions = [markdown({codeLanguages: languages, completeHTMLTags: false}),
        goLanguage.data.of({fenceProbe: 'go', commentTokens: {line: '// probe'}})];
    const create = doc => EditorState.create({doc, extensions});
    const inspect = (state, raw = source) => {
        const {byteAt} = projectedOffsets(raw);
        const span = range => range ? [byteAt(range.from), byteAt(range.to)] : null;
        const block = state.doc.line(5);
        const body = state.doc.line(6);
        const open = block.to - 1;
        const name = block.from + block.text.indexOf('f()');
        const bracket = matchBrackets(state, open, 1);
        return {
            fold: span(foldable(state, block.from, block.to)),
            bracket: bracket ? [span(bracket.start), span(bracket.end), bracket.matched] : null,
            indent: getIndentation(state, body.from + 2) ?? null,
            go: goLanguage.isActiveAt(state, name),
            markers: state.languageDataAt('fenceProbe', name),
            comments: state.languageDataAt('commentTokens', name).map(tokens => tokens.line ?? null),
            autocomplete: state.languageDataAt('autocomplete', name).length,
        };
    };
    const cold = create(source);
    const original = syntaxTree(cold);
    assert(!description.support);
    const pending = inspect(cold);
    const support = await description.load();
    assert.equal(support.language, goLanguage);
    assert.deepEqual(inspect(cold), pending);
    const stage = ensureSyntaxTree(cold, cold.doc.length, 1000);
    assert(stage && stage !== original);
    assert.equal(syntaxTree(cold), original);
    const publishedState = cold.update({}).state;
    assert.equal(syntaxTree(publishedState), stage);
    const published = inspect(publishedState);
    assert.deepEqual(published, {
        fold: [44, 68], bracket: [[43, 44], [68, 69], true], indent: 2,
        go: true, markers: ['go'], comments: ['// probe', '//'], autocomplete: 0,
    });
    assert.deepEqual(inspect(create(source)), published);

    // A closing brace inside a string must not be picked as the block's mate.
    const from = publishedState.doc.toString().indexOf('界') + '界'.length;
    const edit = publishedState.update({changes: {from, insert: '}'}});
    const editedSource = projectInput(source, edit);
    const edited = inspect(edit.state, editedSource);
    assert.deepEqual(edited, {...published, fold: [44, 69], bracket: [[43, 44], [69, 70], true]});
    assert.deepEqual(inspect(publishedState), published);
    assert.deepEqual(inspect(cold), pending);

    const packages = ['@codemirror/lang-markdown', '@codemirror/language-data', '@codemirror/lang-go',
        '@codemirror/state', '@codemirror/language', '@lezer/go'].map(packageName => {
        const {name, version, tarball, integrity, commit} = pins.get(packageName);
        return {name, version, tarball, integrity, commit};
    });
    const byte = projectedOffsets(source).byteAt(from);
    for (const row of [{packages, source, change: [byte, byte, '}']},
        {step: 'pending', ...pending}, {step: 'published', ...published}, {step: 'edited', ...edited}]) {
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
