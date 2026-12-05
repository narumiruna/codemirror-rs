// Shared pinned oracle for contiguous LR mounts.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

export async function captureMountedLinePolicy({
    id, name, aliases = [id], body, invalid, probeIndent = false,
    styleNode = 'String', commentTag = 'lineComment', materializeLf = false,
}) {
    assert.equal(process.argv.length, 3, 'expected a directory of pinned npm archives');
    const scratch = mkdtempSync(join(tmpdir(), `${id}-mounted-lines.`));
    try {
        const {load} = pinnedModules(resolve(process.argv[2]), scratch);
        const packageModule = await load(`@codemirror/lang-${id}`);
        const support = packageModule[id];
        const stockLanguage = packageModule[`${id}Language`];
        const {markdown} = await load('@codemirror/lang-markdown');
        const {yamlFrontmatter} = await load('@codemirror/lang-yaml');
        const {LanguageDescription, forceParsing, getIndentation, indentNodeProp, syntaxTree} = await load('@codemirror/language');
        const {EditorState, Text} = await load('@codemirror/state');
        const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
        const props = [styleTags({[styleNode]: tags.atom})];
        if (probeIndent) props.push(indentNodeProp.add(probeIndent));
        const custom = stockLanguage.configure({strict: true, props});
        const stock = LanguageDescription.of({name, alias: aliases, support: support()});
        const heading = '# 説明 😀\r\n\r\n';
        const header = '---\r\ntitle: 説明 😀\n---\r\n';
        const fence = '```\r\n';
        const configuredName = `${id}-conf`;
        const cases = [
            ['markdown-stock', heading + '```' + id + ' metadata\r\n', fence, markdown({codeLanguages: [stock]})],
            ['markdown-named', heading + '```' + configuredName + ' metadata\n', fence,
                markdown({codeLanguages: info => info === configuredName ? custom : null})],
            ['markdown-fallback', heading + fence, fence, markdown({defaultCodeLanguage: custom})],
            ['yaml-stock', header, '', yamlFrontmatter({content: support()})],
            ['yaml-configured', header, '', yamlFrontmatter({content: custom})],
        ];
        function open(source, host, separator) {
            // Match the native shape, where LF and CRLF stay existing breaks.
            const doc = separator === null ? source : Text.of(source.split(/\r?\n/));
            return EditorState.create({doc, extensions: [host, stockLanguage.data.of({probe: `${id}-body`}),
                separator === null ? [] : EditorState.lineSeparator.of(separator)]});
        }
        function capture(state, source) {
            const {units, byteAt} = projectedOffsets(source);
            const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
            assert(forceParsing(view, units, 5000));
            assert.equal(view.state.doc.length, units);
            const paint = [];
            const watched = [[commentTag, tags[commentTag]], ['string', tags.string], ['atom', tags.atom]];
            const mounts = stockLanguage.findRegions(view.state);
            assert.equal(mounts.length, 1);
            const regions = mounts.map(({from, to}) => [byteAt(from), byteAt(to)]);
            const data = [0, mounts[0].from + 1].map(at => [byteAt(at),
                stockLanguage.isActiveAt(view.state, at, 1), view.state.languageDataAt('probe', at, 1)]);
            highlightTree(syntaxTree(view.state), {style: tagged => watched.find(([, tag]) => tagged.includes(tag))?.[0] ?? ''},
                (from, to, tag) => {
                    const start = byteAt(from), end = byteAt(to);
                    if (regions[0][0] <= start && end <= regions[0][1]) paint.push([start, end, tag]);
                });
            assert(paint.some(([, , tag]) => tag === commentTag));
            const indent = probeIndent ? [] : undefined;
            if (indent) {
                for (let n = view.state.doc.lineAt(mounts[0].from).number; n <= view.state.doc.lines; n++) {
                    const {from} = view.state.doc.line(n);
                    if (from >= mounts[0].to) break;
                    if (from > mounts[0].from) indent.push([byteAt(from), getIndentation(view.state, from)]);
                }
            }
            return [view.state, {regions, paint, data, indent}];
        }
        for (const [mode, prefix, suffix, host] of cases) {
            for (const separator of [null, '\n', '\r\n', '||']) {
                const raw = prefix + body + suffix;
                // The explicit-LF Lezer control has actual stored LF breaks.
                // Its raw physical CRLF case has a separate oracle.
                const source = materializeLf && separator === '\n' ? raw.replaceAll('\r\n', '\n') : raw;
                const from = source.indexOf('鳥'), to = from + '鳥'.length, insert = '新しい鳥';
                const at = index => source.slice(0, index).replaceAll('\r\n', '\n').length;
                const {byteAt} = projectedOffsets(source);
                const edit = [byteAt(at(from)), byteAt(at(to)), insert];
                const edited = source.slice(0, from) + insert + source.slice(to);
                const [start, before] = capture(open(source, host, separator), source);
                const tr = start.update({changes: {from: at(from), to: at(to), insert}});
                const [, after] = capture(tr.state, edited);
                assert.deepEqual(after, capture(open(edited, host, separator), edited)[1]);
                let malformed;
                if (mode === 'markdown-named' || mode === 'yaml-configured') {
                    const [badFrom, badTo] = invalid(source);
                    const next = source.slice(0, badFrom) + ')' + source.slice(badTo);
                    malformed = {edit: [byteAt(at(badFrom)), byteAt(at(badTo)), ')']};
                    try {
                        const change = start.update({changes: {from: at(badFrom), to: at(badTo), insert: ')'}});
                        malformed.after = capture(change.state, next)[1];

                    } catch (error) {
                        if (!(error instanceof SyntaxError)) throw error;
                        const pos = /^No parse at (\d+)$/.exec(error.message);
                        assert(pos);
                        malformed.errorAt = projectedOffsets(next).byteAt(Number(pos[1]));
                    }
                }
                let deferred;
                if (mode === 'markdown-stock' && separator === '||') {
                    const gate = Promise.withResolvers();
                    const lazy = LanguageDescription.of({name, alias: aliases, load: () => gate.promise});
                    const waiting = open(source, markdown({codeLanguages: [lazy]}), separator);
                    const pending = () => stockLanguage.findRegions(waiting).map(({from, to}) => [byteAt(from), byteAt(to)]);
                    const pendingRegions = pending();
                    assert.deepEqual(pendingRegions, []);
                    gate.resolve(support());
                    await lazy.load();
                    assert.deepEqual(pending(), pendingRegions);
                    const [, ready] = capture(waiting, source);
                    assert.deepEqual(ready, before);
                    assert.deepEqual(pending(), pendingRegions);
                    deferred = {pendingRegions, ready};
                }
                console.log(JSON.stringify({name: mode, separator, source, edit, edited, before, after, malformed, deferred}));
            }
        }
    } finally {
        rmSync(scratch, {recursive: true, force: true});
    }
}
