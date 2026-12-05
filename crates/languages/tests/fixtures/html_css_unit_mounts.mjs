// node html_css_unit_mounts.mjs <local npm archives> > html_css_unit_mounts.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-css-unit-mounts-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const emit = row => console.log(JSON.stringify(row));

try {
    const {load, pins} = pinnedModules(archives, scratch);
    // The shared loader can download missing archives. Require local files first.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const names = ['@codemirror/lang-html', '@codemirror/lang-css', '@lezer/html', '@lezer/css'];
    assert.equal(pins.get(names[0]).version, '6.4.12');
    assert.equal(pins.get(names[1]).version, '6.3.1');
    const {htmlLanguage} = await load(names[0]);
    const {cssLanguage} = await load(names[1]);
    const {NodeProp, IterMode} = await load('@lezer/common');
    const {parser: raw} = await load('@lezer/html');
    const {Text, EditorState} = await load('@codemirror/state');
    const {bidiIsolates, foldable, getIndentation, matchBrackets, forceParsing, syntaxTree} =
        await load('@codemirror/language');
    const {cursorSyntaxLeft, cursorSyntaxRight, selectParentSyntax} = await load('@codemirror/commands');
    const {insertBracket} = await load('@codemirror/autocomplete');
    const {Direction} = await load('@codemirror/view');
    const {highlightTree, tags} = await load('@lezer/highlight');
    emit({pins: names.map(name => {
        const pin = pins.get(name);
        return [name, pin.version, pin.integrity];
    }), openerEdges: [[1005, 0], [1006, 0], [1017, 0], [0, 1013], [0, 1014]].map(([before, after]) => {
        const opener = `<style ${' '.repeat(before)}>`;
        const state = complete(EditorState.create({doc: opener + 'p{}' + ' '.repeat(after) + '</style>', extensions: [htmlLanguage]}));
        return [before, after, [-1, 1].map(side => cssLanguage.isActiveAt(state, opener.length, side))];
    })});
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    tagNames.set(tags.constant(tags.className), 'className.constant');
    const isolates = bidiIsolates({alwaysIsolate: true});
    const styles = cssLanguage.parser.configure({top: 'Styles'});
    const sheets = cssLanguage.parser;
    function rows(tree) {
        const result = [];
        let depth = 0;
        tree.iterate({enter(node) {
            result.push([depth++, node.type.id, node.name, node.from, node.to]);
        }, leave() { depth--; }});
        return result;
    }
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function storedLines(doc) {
        return Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text));
    }
    function check(label, state, edit) {
        const doc = state.doc, tree = syntaxTree(state), source = doc.toString();
        function query(run) {
            // Start each probe outside the overlay so the reference's cached
            // resolution path from the previous probe does not pick a layer.
            tree.resolve(0, 1);
            tree.resolveInner(0, 1);
            return run();
        }
        const mounts = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const {parser, overlay, bracketed} = mount;
            assert(parser === styles || parser === sheets || parser.nodeSet === styles.nodeSet);
            const root = mount.tree.type.name;
            assert.equal(root, overlay ? 'Styles' : 'StyleSheet');
            assert(!overlay || overlay.length === 1);
            const from = node.from + (overlay ? overlay[0].from : 0);
            const to = overlay ? node.from + overlay[0].to : node.to;
            const plain = (overlay ? styles : sheets).parse(source.slice(from, to));
            assert.deepEqual(rows(mount.tree), rows(plain));
            mounts.push({root, holder: [node.name, node.from, node.to], range: [from, to],
                bracketed, lines: storedLines(doc.slice(from, to)), syntax: rows(mount.tree)});
        }});
        assert.deepEqual(rows(raw.parse(source)), rows({iterate: options =>
            tree.iterate({...options, mode: IterMode.IgnoreMounts})}));
        assert.deepEqual(cssLanguage.findRegions(state).map(span), mounts.map(m => m.range));
        const data = Array.from({length: doc.length + 1}, (_, at) => {
            const sides = [-1, 1].map(side => {
                const [probe] = state.languageDataAt('probe', at, side);
                assert.equal(cssLanguage.isActiveAt(state, at, side), probe === 'css');
                assert.equal(htmlLanguage.isActiveAt(state, at, side), probe === 'html');
                return probe === 'css' ? 'C' : 'H';
            });
            return sides.join('');
        }).join('');
        const highlights = [];
        highlightTree(tree, {style: set => set.map(tag => {
            assert(tagNames.has(tag), `unknown tag ${tag}`);
            return tagNames.get(tag);
        }).join(' ')}, (from, to, tag) => {
            const previous = highlights.at(-1);
            if (previous && previous[1] === from && previous[2] === tag) previous[1] = to;
            else highlights.push([from, to, tag]);
        });
        const folds = Array.from({length: doc.lines}, (_, i) => {
            const line = doc.line(i + 1);
            return [span(line), span(query(() => foldable(state, line.from, line.to)))];
        });
        const points = new Set(mounts.flatMap(({range: [from, to]}) =>
            [from, from + 1, to - 1, to].filter(pos => 0 <= pos && pos <= doc.length)));
        for (const hit of source.matchAll(/red|calc|color|\{|\}/g)) points.add(hit.index);
        const indent = [...new Set([...points, ...folds.map(([line]) => line[0])])]
            .map(at => [at, query(() => getIndentation(state, at)) ?? null]);
        const brackets = [...points, ...Array.from(source.matchAll(/[(){}\[\]]/g), hit => hit.index)]
            .flatMap(at => [-1, 1].map(side => {
                const hit = query(() => matchBrackets(state, at + Number(side < 0), side));
                return [at + Number(side < 0), side, hit ? [span(hit.start), span(hit.end), hit.matched] : null];
            }));
        const selection = [...points].map(at => {
            const selected = state.update({selection: {anchor: at}}).state;
            function run(command, read) {
                let result = null;
                query(() => command({state: selected, textDirectionAt: () => Direction.LTR, dispatch(tr) {
                    result = read(tr.state.selection.main);
                }}));
                return result;
            }
            return [at, run(selectParentSyntax, span), run(cursorSyntaxLeft, range => range.head),
                run(cursorSyntaxRight, range => range.head)];
        });
        const quotes = Array.from(source.matchAll(/('|")a  b\1|content: ;/g), hit => {
            const at = hit.index + (hit[1] ? 3 : 'content: '.length);
            const quote = hit[1] || '"';
            const selected = state.update({selection: {anchor: at}}).state;
            const inserted = query(() => insertBracket(selected, quote));
            return [at, units(quote), inserted ? [storedLines(inserted.newDoc), inserted.newSelection.main.head] : null];
        });
        const iso = [];
        const iter = isolates[0].create({state, visibleRanges: [{from: 0, to: doc.length}]}).decorations.iter();
        for (; iter.value; iter.next()) iso.push([iter.from, iter.to, iter.value.spec.attributes.dir]);
        emit({label, edit, lines: storedLines(doc), mounts, data, highlights, folds, indent, brackets, selection, quotes, iso});
    }
    function create(lines) {
        return complete(EditorState.create({doc: Text.of(lines), extensions: [htmlLanguage,
            htmlLanguage.data.of({probe: 'html'}), cssLanguage.data.of({probe: 'css'}),
            EditorState.lineSeparator.of('|'), isolates]}));
    }
    const start = create(['<main><style style="color:red">\r', '  /* \ud800\n😀 */',
        '  .x {', '    --x: "\udc00";', '    width: calc(2px + 1px);', '  }',
        '</style><p style=width:2px title="&amp;" style=\'color:red\'>x</p></main>']);
    check('stored lines', start);
    const from = start.doc.toString().indexOf('2px');
    const insert = '4px|        ';
    const edited = complete(start.update({changes: {from, to: from + 3, insert}}).state);
    check('edit in CSS', edited, [from, from + 3, units(insert)]);
    const color = edited.doc.toString().indexOf('red');
    const recolored = complete(edited.update({changes: {from: color, to: color + 3, insert: 'blue'}}).state);
    check('edit in style attribute', recolored, [color, color + 3, units('blue')]);
    const tag = recolored.doc.toString().indexOf('<style') + '<style'.length;
    const disable = ' lang="scss"';
    check('edit routing', complete(recolored.update({changes: {from: tag, insert: disable}}).state),
        [tag, tag, units(disable)]);
    check('retained', start);
    check('stored attribute', create(['<p style="color:red;\r', ' /* \ud800\n\udc00 */', ' width: calc(2px)">x</p>']));
    for (const [label, source] of [
        ['route and empty', '<main><STYLE TYPE="bad"></style><style lang="css" type="TeXt/X-CsS">p{}</style><style lang=CSS>p{}</style><style type=css type=bad>x</style><style type=bad type>x{}</style><p STYLE="a:b" style="" style=\'\' style></p></main>'],
        ['nested and quoted', '<main><p style="content:\'&amp;\ud800\'; width: calc(2px)">x</p><style>\n/* <p style=width:2px> */\n.x { &.y { color:red } }\n</style></main>'],
        ['unfinished style', '<style>.x { color:red }'],
        ['empty style at eof', '<style>'],
        ['empty style with opening overlay', '<style style="color:red"></style>'],
        ['unfinished quote', '<p style="content:\'😀\ud800\''],
        ['quote splits a pair', '<p style="😀'],
        ['quote only', '<p style="'],
        ['unquoted at eof', '<p style=color:red'],
        ['type uses raw quotes', '<style type="cssZ>'],
        ['quoted input', `<p style='content:"a  b"; content: ;'></p><style>p{ content:'a  b'; content: ; }</style>`],
    ]) check(label, create([source]));
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
