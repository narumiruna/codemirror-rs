// node xml_utf16_viewport.mjs <local-archive-root> > xml_utf16_viewport.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-utf16-viewport-'));
const units = s => s.split('').map(ch => ch.charCodeAt(0));
const range = span => span ? [span.from, span.to] : null;

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // The loader verifies SHA-512. Require local files before any call to load.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    for (const [name, version] of [['@lezer/xml', '1.0.6'], ['@codemirror/lang-xml', '6.1.0'],
        ['@codemirror/state', '6.7.6'], ['@codemirror/language', '6.13.1']]) {
        assert.equal(pins.get(name).version, version);
    }
    const {completeFromSchema, xml: xmlSupport, xmlLanguage} = await load('@codemirror/lang-xml');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {EditorState, Text} = await load('@codemirror/state');
    const {DocInput, Language, ParseContext, bidiIsolates, ensureSyntaxTree, foldable, getIndentation,
        matchBrackets, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {Direction} = await load('@codemirror/view');
    const {NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const isolations = {Comment: 'ltr', CloseTag: 'rtl'};
    const xml = xmlLanguage.configure({bufferLength: 0, props: [NodeProp.isolate.add(isolations)]});
    const bidi = bidiIsolates({alwaysIsolate: true});
    const lines = ['<😀 a="x\r\n😀\ud800">', '  <kid>', '    <!--\ud800🦀\udc00-->😀',
        '  </kid>', '  <tail>old</tail>', '</😀>'];
    const doc = Text.of(lines), source = doc.toString();
    const schema = {elements:[{name:'😀', top:true, children:['kid', 'tail']}, {name:'kid'}, {name:'tail'}],
        attributes:[{name:'a', global:true, values:['one', '\ud800']}]};
    const support = xmlSupport({...schema, autoCloseTags:false});
    const schemaSource = completeFromSchema(schema.elements, schema.attributes);
    const initial = EditorState.create({doc, extensions: [xml, support.support, bidi,
        EditorState.lineSeparator.of('||')]});
    assert.equal(initial.sliceDoc(), lines.join('||'));
    const LanguageState = initial.field(Language.state).constructor;
    // Replace the eager editor bootstrap with a caller-controlled context.
    const context = ParseContext.create(xml.parser, initial, {from: 0, to: doc.length});
    const publish = state => state.update({effects: Language.setState.of(new LanguageState(context))}).state;
    let published = publish(initial);
    const pair = source.indexOf('😀') + 1, crlf = source.indexOf('\r') + 1;
    const comment = source.indexOf('🦀') + 1, childEnd = source.indexOf('</kid>') + '</kid>'.length;
    const tail = source.indexOf('<tail>') + 1;
    const probes = [pair, crlf, doc.line(3).from, tail, doc.length];
    const folds = [doc.line(1), doc.line(2), doc.line(5)].map(range);
    const bracketProbes = [pair, source.indexOf('<kid>') + 1, tail];
    const parentProbes = [pair, tail];
    const completionProbes = [0, 1, pair, crlf, source.indexOf('"'), source.indexOf('kid') + 1,
        comment, childEnd, tail, source.lastIndexOf('😀') + 1, doc.length];
    const capture = state => {
        const tree = syntaxTree(state), rows = [], paint = [], marks = [];
        let depth = 0;
        tree.iterate({enter: node => rows.push([depth++, node.type.id, node.name, node.from, node.to]),
            leave: () => depth--});
        highlightTree(tree, {style: list => list.map(tag => {
            assert(names.has(tag));
            return names.get(tag);
        }).join(' ') || null}, (from, to, tags) => paint.push([from, to, tags]));
        const view = {state, textDirection: Direction.LTR, visibleRanges: [{from: 0, to: doc.length}]};
        const iter = bidi[0].create(view).decorations.iter();
        for (; iter.value; iter.next()) marks.push([iter.from, iter.to, iter.value.spec.attributes.dir]);
        return {rows, paint, marks, columns: probes.map(at => getIndentation(state, at)),
            completions: completionProbes.map(pos => [false, true].map(explicit => {
                const sources = state.languageDataAt('autocomplete', pos, -1);
                const context = new CompletionContext(state, pos, explicit);
                const result = schemaSource(context);
                assert.equal(sources.length, tree.length ? 1 : 0);
                if (sources.length) assert.deepEqual(sources[0](context), result);
                return result ? [result.from, result.to ?? null, result.options.map(o => units(o.label))] : null;
            })),
            folds: folds.map(([from, to]) => range(foldable(state, from, to))),
            brackets: bracketProbes.map(at => {
                const hit = matchBrackets(state, at, 1);
                return hit ? [range(hit.start), range(hit.end), hit.matched] : null;
            }),
            parent: parentProbes.map(anchor => {
                // The pinned command can drive parsing. Probe only its published tree.
                if (anchor > tree.length) return null;
                let span = null;
                selectParentSyntax({state: state.update({selection: {anchor}}).state,
                    dispatch(tr) { span = range(tr.newSelection.main); }});
                return span;
            })};
    };
    const before = capture(published), stages = [];
    assert.deepEqual(before.rows, []);
    for (const at of [pair, crlf, comment, childEnd, doc.length]) {
        const previous = published, retained = capture(previous);
        const ready = ensureSyntaxTree(previous, at, 5000);
        assert(ready);
        assert.deepEqual(capture(previous), retained);
        const available = [at, at + 1].map(pos => pos <= doc.length && syntaxTreeAvailable(previous, pos));
        published = publish(previous);
        assert.equal(syntaxTree(published), ready);
        assert.deepEqual(capture(previous), retained);
        // Cross-check the staged editor tree against the unbuffered parser cutoff.
        const partial = xml.parser.startParse(new DocInput(doc));
        if (at < doc.length) partial.stopAt(at);
        let direct;
        while (!(direct = partial.advance())) {}
        assert.equal(ready.toString(), direct.toString());
        assert.equal(ready.length, direct.length);
        stages.push({at, available, published: capture(published)});
    }
    console.log(JSON.stringify({lines: lines.map(units), probes, folds, bracketProbes, parentProbes, completionProbes,
        before, stages}));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
