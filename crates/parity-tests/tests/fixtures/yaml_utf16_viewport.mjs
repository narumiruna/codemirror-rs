// node yaml_utf16_viewport.mjs <local-archive-root> > yaml_utf16_viewport.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'yaml-utf16-viewport-'));
const units = source => source.split('').map(ch => ch.charCodeAt(0));
const rows = tree => {
    const result = [];
    let depth = 0;
    tree.iterate({
        enter(node) { result.push([depth++, node.type.id, node.name, node.from, node.to]); },
        leave() { depth--; },
    });
    return result;
};

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Check local files first: the shared loader verifies their SHA-512 digests.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    for (const [name, version] of [['@lezer/yaml', '1.0.4'], ['@codemirror/lang-yaml', '6.1.3'],
        ['@codemirror/state', '6.7.6'], ['@codemirror/language', '6.13.1']]) {
        assert.equal(pins.get(name).version, version);
    }
    const {yamlLanguage} = await load('@codemirror/lang-yaml');
    const {EditorState, Text} = await load('@codemirror/state');
    const {DocInput, Language, ParseContext, ensureSyntaxTree, foldable,
        getIndentation, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const yaml = yamlLanguage.configure({bufferLength: 0});
    const strict = yaml.configure({strict: true});
    const lines = ['# 😀\ud800\r\nouter:', '  - |+2', '    😀\ud800', '    \udc00x',
        '  - ["😀\udc00",', '      \ud800, tail]', 'trailer: old  ', ''];
    const doc = Text.of(lines), source = doc.toString();
    const state = doc => EditorState.create({doc, extensions: [yaml, yaml.data.of({probe: 'yaml'}),
        EditorState.lineSeparator.of('||')]});
    const initial = state(doc);
    assert.equal(initial.sliceDoc(), lines.join('||'));
    const LanguageState = initial.field(Language.state).constructor;
    // Reset the pin's eager bootstrap so the first stage is also private.
    const context = ParseContext.create(yaml.parser, initial, {from: 0, to: doc.length});
    const publish = state => state.update({effects: Language.setState.of(new LanguageState(context))}).state;
    let published = publish(initial);
    const crlfSplit = source.indexOf('\r') + 1;
    const quoteSplit = source.lastIndexOf('😀') + 1;
    const probes = [crlfSplit, quoteSplit, doc.line(6).from, doc.line(7).from];
    const folds = [doc.line(2), doc.line(5)].map(({from, to}) => [from, to]);
    function capture(state) {
        return {
            rows: rows(syntaxTree(state)),
            columns: probes.map(at => getIndentation(state, at)),
            folds: folds.map(([from, to]) => {
                const span = foldable(state, from, to);
                return span && [span.from, span.to];
            }),
            data: state.languageDataAt('probe', quoteSplit),
        };
    }
    const stages = [];
    for (const at of [crlfSplit, quoteSplit, doc.length - 1, doc.length]) {
        const before = published, retained = capture(before);
        const ready = ensureSyntaxTree(before, at, 5000);
        assert(ready);
        assert.deepEqual(capture(before), retained);
        const available = [at, at + 1].map(next => next <= doc.length && !!syntaxTreeAvailable(before, next));
        published = publish(before);
        assert.equal(syntaxTree(published) === ready, true);
        assert.deepEqual(capture(before), retained);
        stages.push({at, available, published: capture(published)});
    }
    const tail = source.indexOf('old');
    const insert = '[\udc00, 🦀, \ud800]';
    const edited = initial.update({changes: {from: tail, to: tail + 3, insert}}).state;
    assert.equal(edited.doc.toString(), source.slice(0, tail) + insert + source.slice(tail + 3));
    console.log(JSON.stringify({lines: lines.map(units), probes, folds, stages,
        edit: [tail, tail + 3, units(insert)], edited: capture(state(edited.doc))}));

    function strictResult(doc, at = doc.length) {
        const parse = strict.parser.startParse(new DocInput(doc));
        if (at < doc.length) parse.stopAt(at);
        try {
            let tree;
            while (!(tree = parse.advance())) {}
            return {rows: rows(tree)};
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
    }
    const strictLines = ['outer:', '  - ["😀\ud800", \udc00, ok]', ''];
    const valid = Text.of(strictLines);
    const invalidAt = valid.toString().indexOf('ok');
    const invalid = valid.replace(invalidAt, invalidAt + 2, Text.of(['@']));
    const cutoff = valid.toString().indexOf('😀') + 1;
    const partial = strictResult(valid, cutoff);
    const error = strictResult(invalid);
    assert.equal(error.offset, invalidAt);
    console.log(JSON.stringify({lines: strictLines.map(units),
        cutoff, partial, edit: [invalidAt, invalidAt + 2, units('@')], error, complete: strictResult(valid)}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
