// node crates/parity-tests/tests/fixtures/markdown_catalog_nested.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

const root = realpathSync(mkdtempSync(join(tmpdir(), 'markdown-catalog-nested-')));
try {
    const {pins, load} = pinnedModules(resolve(process.argv[2]), root);
    for (const pkg of ['@codemirror/lang-markdown', '@codemirror/language-data']) {
        assert.equal(pins.get(pkg).version, '6.5.2', pkg);
    }
    const {languages} = await load('@codemirror/language-data');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState} = await load('@codemirror/state');
    const {ensureSyntaxTree, foldable, getIndentation, IndentContext, LanguageDescription, syntaxTree} =
        await load('@codemirror/language');
    const {highlightTree, tagHighlighter, tags} = await load('@lezer/highlight');
    const language = markdown({codeLanguages: languages}).language;
    const description = name => languages.find(entry => entry.name === name);
    assert.equal(LanguageDescription.matchLanguageName(languages, 'markdown', true), description('Markdown'));
    assert.equal(LanguageDescription.matchLanguageName(languages, 'md', true), null);
    assert.equal(LanguageDescription.matchFilename(languages, 'nested.md'), description('Markdown'));

    const sourceFor = label => [
        '````' + label, '# nested heading', '', '<section>',
        '<script>const banner = "😀";</script>', '</section>', '',
        '```javascript', 'const child = 1;', '```', '````',
    ].map(line => '> ' + line).join('\r\n') + '\r\n';
    const source = sourceFor('markdown');
    const create = (doc, ...extra) => EditorState.create({doc, extensions: [language, ...extra]});
    const cold = create(source);
    const original = syntaxTree(cold);
    assert(!description('Markdown').support);
    const markers = [];
    for (const name of ['Markdown', 'HTML', 'JavaScript']) {
        const {language: child} = await description(name).load();
        if (name === 'Markdown') assert.equal(child.data, language.data);
        markers.push(child.data.of({fenceProbe: name}));
    }
    const staged = ensureSyntaxTree(cold, cold.doc.length, 1000);
    assert(staged && staged !== original);
    assert.equal(syntaxTree(cold), original);
    const published = cold.update({}).state;
    assert.equal(syntaxTree(published), staged);

    const highlighter = tagHighlighter([
        {tag: tags.heading1, class: 'heading1'},
        {tag: tags.tagName, class: 'tagName'},
        {tag: tags.definition(tags.variableName), class: 'variableDefinition'},
        {tag: tags.string, class: 'string'},
        {tag: tags.monospace, class: 'monospace'},
    ]);
    const cases = [
        ['nested heading', 'ATXHeading1', 'heading1', 'Markdown'],
        ['section', 'TagName', 'tagName', 'HTML'],
        ['banner', 'VariableDefinition', 'variableDefinition', 'JavaScript'],
        ['"😀"', 'String', 'string', 'JavaScript'],
        ['/section', 'TagName', 'tagName', 'HTML'],
        ['child', 'CodeText', 'monospace', 'Markdown'],
    ];
    for (const label of ['markdown', 'md']) {
        const source = sourceFor(label);
        const state = create(source, ...markers);
        const tree = syntaxTree(state);
        const doc = state.doc.toString();
        const {byteAt} = projectedOffsets(source);
        const spans = [];
        highlightTree(tree, highlighter, (from, to, style) => spans.push({from, to, style}));
        if (label === 'markdown') assert.equal(tree.toString(), staged.toString());
        const probes = cases.map(([needle, node, style, marker]) => {
            const from = doc.indexOf(needle) + Number(needle === '/section');
            const to = from + needle.length - Number(needle === '/section');
            const at = from + 1;
            const actualNode = tree.resolveInner(at, 1).name;
            assert.equal(actualNode, label === 'markdown' ? node : 'CodeText');
            const styles = spans.filter(span => span.from <= from && to <= span.to).map(span => span.style);
            assert.deepEqual(styles, [label === 'markdown' ? style : 'monospace']);
            const commentTokens = side => state.languageDataAt('commentTokens', at, side)
                .map(value => [value.line ?? null, value.block ? [value.block.open, value.block.close] : null]);
            const comments = label === 'markdown' ? commentTokens(1) : null;
            if (label === 'markdown') {
                for (const side of [-1, 1]) {
                    assert.deepEqual(state.languageDataAt('fenceProbe', at, side), [marker]);
                    assert.equal(state.languageDataAt('autocomplete', at, side).length, 0);
                    assert.deepEqual(commentTokens(side), comments);
                }
            }
            return {needle, range: [byteAt(from), byteAt(to)], at: byteAt(at), node: actualNode, styles,
                markers: label === 'markdown' ? [marker] : null, comments};
        });
        const folds = ['nested heading', '<section>', '```javascript'].map(needle => {
            const line = state.doc.lineAt(doc.indexOf(needle));
            const fold = foldable(state, line.from, line.to);
            return {line: [byteAt(line.from), byteAt(line.to)],
                range: fold ? [byteAt(fold.from), byteAt(fold.to)] : null};
        });
        const overrides = new IndentContext(state, {overrideIndentation: () => 7});
        const indents = ['nested heading', '<section>', '<script>', '</section>', 'const child'].flatMap(needle => {
            const at = doc.indexOf(needle) + 1;
            return [at, state.doc.lineAt(at).to].map(pos => ({
                at: byteAt(pos), stock: getIndentation(state, pos), override: getIndentation(overrides, pos),
                split: getIndentation(new IndentContext(state, {simulateBreak: pos}), pos)
            }));
        });
        console.log(JSON.stringify({label, source, probes, folds, indents}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
