// node java_markdown_line_policy.mjs <archive-root> > java_markdown_line_policy.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'java-markdown-lines.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {java, javaLanguage} = await load('@codemirror/lang-java');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {LanguageDescription, forceParsing, syntaxTree} = await load('@codemirror/language');
    const {EditorState, Text} = await load('@codemirror/state');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');

    const members = javaLanguage.configure({top: 'ClassContent', strict: true,
        props: [styleTags({StringLiteral: tags.atom})]});
    const fields = ['  // 😀\r  String hidden = "鳥";', '  String shown = "舟";'];
    const header = '# 前書き 😀\r\n\r\n';
    const memberBody = fields.join('\r\n') + '\n```\r\n';
    const programBody = `class Example {\r\n${fields.join('\r\n')}\n}\r\n\`\`\`\r\n`;
    const stock = LanguageDescription.of({name: 'Java', support: java()});
    const cases = [
        ['configured-named', '```java-members metadata\r\n' + memberBody,
            markdown({codeLanguages: name => name === 'java-members' ? members : null})],
        ['configured-fallback', '```\r\n' + memberBody, markdown({defaultCodeLanguage: members})],
        ['stock-catalog', '```java metadata\r\n' + programBody, markdown({codeLanguages: [stock]})],
        ['stock-fallback', '```\r\n' + programBody, markdown({defaultCodeLanguage: java()})],
    ];

    function open(source, host, separator) {
        // Feed the same logical editor lines as native Text. In explicit
        // mode existing LF/CRLF are still breaks and lone CR stays literal.
        const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
        return EditorState.create({doc, extensions: [host,
            separator === null ? [] : EditorState.lineSeparator.of(separator)]});
    }

    function capture(state, source) {
        const {units, byteAt} = projectedOffsets(source);
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5000));
        assert.equal(view.state.doc.length, units);
        const tree = syntaxTree(view.state);
        const paint = [];
        const watched = [['lineComment', tags.lineComment], ['string', tags.string], ['atom', tags.atom]];
        highlightTree(tree, {style: tagged => watched.find(([, tag]) => tagged.includes(tag))?.[0] ?? ''},
            (from, to, tag) => paint.push([byteAt(from), byteAt(to), tag]));
        const regions = javaLanguage.findRegions(view.state).map(({from, to}) => [byteAt(from), byteAt(to)]);
        assert(regions.length > 0);
        assert(paint.some(([, , tag]) => tag === 'lineComment'));
        return [view.state, {regions, paint}];
    }

    for (const [name, fence, host] of cases) {
        const source = header + fence;
        const from = source.indexOf('鳥'), to = from + '鳥'.length, insert = '新しい鳥';
        const at = index => source.slice(0, index).replaceAll('\r\n', '\n').length;
        const {byteAt} = projectedOffsets(source);
        const edit = [byteAt(at(from)), byteAt(at(to)), insert];
        const edited = source.slice(0, from) + insert + source.slice(to);
        let explicit;
        for (const separator of ['||', '\n', '\r\n', null]) {
            const [start, before] = capture(open(source, host, separator), source);
            const tr = start.update({changes: {from: at(from), to: at(to), insert}});
            const [, after] = capture(tr.state, edited);
            assert.deepEqual(after, capture(open(edited, host, separator), edited)[1]);
            assert.deepEqual(before, capture(start, source)[1]);
            if (separator === null) assert.notDeepEqual(before.paint, explicit.paint);
            else if (explicit) assert.deepEqual(before, explicit);
            else explicit = before;
            let strictEdit;
            if (name === 'configured-named') {
                const badFrom = source.indexOf('String hidden');
                const badTo = source.indexOf(';', badFrom) + 1;
                const bad = source.slice(0, badFrom) + ')' + source.slice(badTo);
                strictEdit = {edit: [byteAt(at(badFrom)), byteAt(at(badTo)), ')']};
                try {
                    const result = start.update({changes: {from: at(badFrom), to: at(badTo), insert: ')'}});
                    strictEdit.after = capture(result.state, bad)[1];
                    assert.notEqual(separator, null, 'default policy should expose the bad token');
                } catch (error) {
                    if (!(error instanceof SyntaxError) || separator !== null) throw error;
                    const pos = /^No parse at (\d+)$/.exec(error.message);
                    assert(pos);
                    strictEdit.errorAt = projectedOffsets(bad).byteAt(Number(pos[1]));
                }
            }
            console.log(JSON.stringify({name, separator, source, edit, edited, before, after, strictEdit}));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
