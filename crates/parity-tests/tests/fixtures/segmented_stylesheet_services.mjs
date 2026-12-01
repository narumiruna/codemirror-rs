// Replay with Node and the directory of SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the directory of pinned archives');
const root = mkdtempSync(join(tmpdir(), 'segmented-stylesheet-services.'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), root);
    const {css} = await load('@codemirror/lang-css');
    const {less} = await load('@codemirror/lang-less');
    const {sass} = await load('@codemirror/lang-sass');
    const {markdown} = await load('@codemirror/lang-markdown');
    const {EditorState, Text} = await load('@codemirror/state');
    const {IndentContext, foldable, forceParsing, getIndentation, LanguageDescription} = await load('@codemirror/language');
    const configs = [
        ['css', css(), ['.box {', ' ¦ color: rgb(1,', '  ¦ 2,', '  ¦ 3);', '}']],
        ['less', less(), ['.box {', ' ¦ width:', '   ¦ 2px;', ' ¦ color: fn(1,', '   ¦ 2);', '}']],
        ['scss', sass(), ['.box {', ' ¦ width:', '   ¦ 2px;', ' ¦ color: rgb(1,', '   ¦ 2, 3);', '}']],
        ['sass', sass({indented: true}), ['.box', ' ¦ width: 2px', ' ¦ color: red', '.next', ' ¦ width: 3px']],
    ];
    for (const [language, support, body] of configs) for (const [mount, intro, prefix] of [
        ['quote', '# 説明 😀\n\n', '> '],
        ['list', '# 説明 😀\n\n- item\n', '  '],
    ]) for (const [separator, lineSep] of [[null, '\n'], ['||', '\r\n']]) {
        const fence = prefix + '```' + language;
        const source = intro.replaceAll('\n', lineSep) + [fence, ...body.map(line => prefix + line.replace('¦', '')), prefix + '```', ''].join(lineSep);
        const {units, byteAt} = projectedOffsets(source);
        const desc = LanguageDescription.of({name: language, support});
        const view = {state: EditorState.create({
            doc: separator === null ? source : Text.of(source.split(/\r?\n/)),
            extensions: [markdown({codeLanguages: [desc]}), separator === null ? [] : EditorState.lineSeparator.of(separator)],
        }), dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, units, 5_000));
        const {state} = view;
        const first = intro.split('\n').length + 1;
        const top = state.doc.line(first).from;
        const folds = [], indents = [];
        for (let i = 0; i < body.length; i++) {
            const line = state.doc.line(first + i);
            const fold = foldable(state, line.from, line.to);
            folds.push([byteAt(line.from), byteAt(line.to), fold && [byteAt(fold.from), byteAt(fold.to)]]);
            const marker = body[i].indexOf('¦');
            if (marker >= 0) {
                const at = line.from + prefix.length + marker;
                const overrideIndentation = pos => pos === top ? 7 : -1;
                const indent = getIndentation(state, at);
                const overridden = getIndentation(new IndentContext(state, {overrideIndentation}), at);
                indents.push([byteAt(at), indent, byteAt(top), overridden]);
            }
        }
        assert(folds.some(([, , fold]) => fold), `${language}: ${mount} fold`);
        assert(indents.some(([, indent]) => indent !== null), `${language}: ${mount} indent`);
        console.log(JSON.stringify({language, mount, source, separator, folds, indents}));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
