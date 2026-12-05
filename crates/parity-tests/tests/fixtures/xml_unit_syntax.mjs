// node crates/parity-tests/tests/fixtures/xml_unit_syntax.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'xml-unit-syntax-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
const emit = row => console.log(JSON.stringify(row));
const range = node => node ? [node.from, node.to] : null;
function rows(tree) {
    const result = [];
    let depth = 0;
    tree.iterate({enter: n => result.push([depth++, n.type.id, n.name, n.from, n.to]),
        leave: () => depth--});
    return result;
}
function refusal(error) {
    if (!(error instanceof SyntaxError)) throw error;
    const match = /^No parse at (\d+)$/.exec(error.message);
    assert(match, error.message);
    return Number(match[1]);
}

try {
    const {pins, load} = pinnedModules(archives, scratch);
    // Fail before the loader can download a missing archive.
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {parser} = await load('@lezer/xml');
    const {xmlLanguage: xml} = await load('@codemirror/lang-xml');
    const {jsonLanguage: json} = await load('@codemirror/lang-json');
    const {Compartment, EditorState, Prec, Text, Transaction} = await load('@codemirror/state');
    const {bracketMatchingHandle, defineLanguageFacet, forceParsing, language, languageDataProp,
        matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const strictXml = xml.configure({strict: true}, 'strict XML');
    const rawStrict = parser.configure({strict: true});
    function parse(parser, source) {
        try {
            const tree = parser.parse(source);
            assert.equal(tree.length, source.length);
            return {rows: rows(tree)};
        } catch (error) {
            return {offset: refusal(error)};
        }
    }
    for (const [name, source] of [
        ['empty', ''],
        ['text with CRLF, CR, LF, pair and lone units', '\r\nA\rB\n😀\ud800-\udc00�'],
        ['text references', '<r>😀＆ &amp; &#32; &#x1F600; &bad!\ud800</r>'],
        ['attribute values and names', '<ns:r xml:lang="😀\r\n\ud800&x;" \udc00x=\'A\rB\nC\' x-2=""/>'],
        ['entities and declaration bodies', '<?p\r\n\ud800?>\r<!DOCTYPE r><r><![CDATA[😀\r\n\udc00]]><!--\ud800\n😀--></r>'],
        ['paired tag names', '<😀><名\r\nx="\ud800" /></😀>'],
        ['lone surrogate names match verbatim', '<\ud800><\udc00 /></\ud800>'],
        ['lone surrogate and replacement names differ', '<\ud800></�>'],
        ['lone surrogate ancestor close', '<\ud800><\udc00></\ud800>'],
        ['external context stops at digits', '<a1><a2></a1></a2>'],
        ['context space before the name', '< 𝄞><x>t</\r\n𝄞>'],
        ['bad attribute syntax at surrogate', '<r 😀=\ud800 x=\'\udc00\'/>'],
        ['bad name start', '<3a\udc00/>'],
        ['missing equals and unquoted value', '<x ready a=bare b="\ud800"/>'],
        ['isolated close', '</\udc00>'],
        ['empty close name', '<a>😀</ >'],
        ['missing close punctuation', '<a>\ud800</a'],
        ['unterminated attribute at EOF', '<r a="\ud800\r\n😀'],
        ['bad reference in unterminated attribute', '<r a="\ud800&bad\n😀'],
        ['unterminated comment', '<!--\udc00\r\n😀'],
        ['unterminated PI', '<?x \ud800'],
        ['unterminated CDATA', '<r><![CDATA[\udc00😀'],
    ]) {
        const permissive = parse(parser, source), strict = parse(rawStrict, source);
        assert.deepEqual(parse(xml.parser, source), permissive, name);
        assert.deepEqual(parse(strictXml.parser, source), strict, name);
        emit({kind: 'raw', name, units: units(source), permissive, strict});
    }

    const root = defineLanguageFacet({probe: 'root default'});
    const rootProp = data => languageDataProp.add(type => type.isTop ? data : undefined);
    const styled = xml.configure({props: [
        rootProp(root),
        styleTags({'Document/...': tags.meta, 'OpenTag/TagName': tags.labelName,
            'AttributeValue!': tags.string}),
        bracketMatchingHandle.add({OpenTag: node => node.getChild('Attribute')}),
    ]}, 'configured XML');
    const noRoot = xml.configure({props: [rootProp(null)]}, 'no XML data');
    const jsonXmlRoot = json.configure({props: [rootProp(xml.data)]}, 'JSON with XML data');
    const handles = {xml, xmlClone: xml, strictXml, styled, noRoot, json, jsonXmlRoot};
    const slot = new Compartment();
    const stockLines = ['<😀 x="a\r\n(b)\rC\nD" y="😀">\r\n[', 'q]<!--\ud800😀\udc00--><kid/>', '</😀>'];
    const extra = [xml.data.of({probe: 'stock XML'}), root.of({probe: 'root entry'}),
        json.data.of({probe: 'JSON'}), Prec.high(xml.data.of({probe: 'first XML'}))];
    let state = EditorState.create({doc: Text.of(stockLines),
        extensions: [slot.of([]), EditorState.lineSeparator.of('||'), extra]});
    const retained = new Map();
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    function spans(tree, from, to) {
        const spans = [];
        highlightTree(tree, {style: tags => tags.map(t => {
            assert(names.has(t), `unknown tag: ${t}`);
            return names.get(t);
        }).join(' ') || null}, (from, to, tags) => {
            const last = spans.at(-1);
            if (last && last[1] === from && last[2] === tags) last[1] = to;
            else spans.push([from, to, tags]);
        }, from, to);
        // The Rust API defines an empty clip as having no spans.
        return from === to ? [] : spans;
    }
    const prefixes = ['</', '\r\n\u00a0\ufeff</', '\u0085</', '\ud800</', '</\n', 'x</'];
    function snapshot(state) {
        const active = state.facet(language), tree = active && syntaxTree(state);
        const doc = state.doc, source = doc.toString();
        const isXml = tree?.topNode.name === 'Document';
        const positions = [0, source.indexOf('😀') + 1, doc.length];
        return {
            active: active?.name ?? null,
            head: state.selection.main.head,
            rendered: units(state.sliceDoc()),
            lines: Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text)),
            rows: tree ? rows(tree) : [],
            regions: xml.findRegions(state).map(range),
            data: positions.map(at => [-1, 1].map(side => ({
                presence: xml.isActiveAt(state, at, side),
                probe: state.languageDataAt('probe', at, side),
                comments: state.languageDataAt('commentTokens', at, side)
                    .map(tokens => [[tokens.block.open, tokens.block.close].map(units), tokens.line ?? null]),
                indent: state.languageDataAt('indentOnInput', at, side)
                    .map(pattern => prefixes.map(prefix => pattern.test(prefix))),
            }))),
            ...(isXml ? {
                clips: [[0, doc.length], [positions[1], positions[1] + 1], [positions[1], positions[1]]],
                paint: [spans(tree, 0, doc.length), spans(tree, positions[1], positions[1] + 1), []],
                brackets: Array.from({length: doc.length + 1}, (_, at) => [-1, 1].flatMap(side => {
                    const match = matchBrackets(state, at, side);
                    return match ? [[at, side, range(match.start), range(match.end), match.matched]] : [];
                })).flat(),
                parent: [0, positions[1], Math.floor(doc.length / 2), doc.length].map(at => {
                    let selected = state.update({selection: {anchor: at}}).state;
                    const steps = [];
                    for (;;) {
                        let tr;
                        if (!selectParentSyntax({state: selected, dispatch(value) { tr = value; }})) break;
                        assert(tr.changes.empty);
                        steps.push([tr.newSelection.main.from, tr.newSelection.main.to,
                            tr.newSelection.main.undirectional, tr.annotation(Transaction.userEvent), tr.scrollIntoView]);
                        selected = tr.state;
                    }
                    return [at, steps];
                }),
            } : {}),
        };
    }
    const complete = state => {
        if (!state.facet(language)) return state;
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    };
    function step(name, {install, edit, select, keep, read, reject} = {}) {
        const previous = state;
        let offset;
        if (!read) {
            const update = () => complete(state.update({
                effects: install && slot.reconfigure(install.map(spec => Array.isArray(spec)
                    ? Prec[spec[1]](handles[spec[0]]) : handles[spec])),
                changes: edit && {from: edit[0], to: edit[1], insert: Text.of(edit[2])},
                selection: select == null ? undefined : {anchor: select},
            }).state);
            if (reject) assert.throws(update, error => (offset = refusal(error)) >= 0);
            else state = update();
        }
        if (keep) retained.set(keep, state);
        const current = read ? retained.get(read) : state;
        const tree = syntaxTree(current);
        emit({kind: 'state', name, install, edit: edit && [edit[0], edit[1], edit[2].map(units)],
            select, keep, read, offset, initial: name === 'stock' ? stockLines.map(units) : undefined,
            sameXml: tree.topNode.name === 'Document' && tree === syntaxTree(previous), ...snapshot(current)});
    }
    const replace = lines => [0, state.doc.length, lines];
    step('stock', {install: ['xml'], keep: 'stock'});
    step('selection inside pair', {select: 2});
    step('clone dedup', {install: ['xml', ['xmlClone', 'high']]});
    const commentPair = state.doc.toString().indexOf('😀', stockLines[0].length + 1);
    step('same parser edits a pair interior in a comment', {edit: [commentPair + 1, commentPair + 2, ['\rX']]});
    const boundary = stockLines[0].length;
    step('replace stored break with literal LF', {edit: [boundary, boundary + 1, ['\n']]});
    step('configured rows and replacement data', {install: ['styled', 'xml'], keep: 'configured'});
    step('strict accepts original exact units', {install: ['strictXml']});
    step('strict refuses divergent surrogate tag', {install: [['strictXml', 'high'], 'json'],
        edit: [2, 3, ['Q']], select: 0, reject: true});
    step('permissive edits at the pair interior', {install: ['xml'], edit: [2, 3, ['Q']], keep: 'recovered'});
    step('strict reconfigure refuses recovered doc', {install: ['strictXml', 'xml'], reject: true});
    step('XML with no root data', {install: ['noRoot', 'xml']});
    step('higher JSON suppresses strict XML', {install: ['strictXml', ['json', 'high']],
        edit: replace(['{"x":"\ud800😀"}'])});
    step('JSON with XML facet but no XML region', {install: ['jsonXmlRoot', ['xml', 'low']]});
    step('higher XML suppresses JSON', {install: ['json', ['xml', 'high']],
        edit: replace(['<\ud800><\udc00>text</\ud800>'])});
    step('detach', {install: []});
    step('read retained stock', {read: 'stock'});
    step('read retained configured', {read: 'configured'});
    step('read retained recovery', {read: 'recovered'});
    emit({kind: 'prefixes', prefixes: prefixes.map(units)});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
