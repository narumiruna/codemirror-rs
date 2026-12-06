// node html_stock_unit_mounts.mjs <local npm archives> > html_stock_unit_mounts.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local SHA-512-pinned npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-stock-unit-mounts-'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const span = value => value ? [value.from, value.to] : null;
const emit = row => console.log(JSON.stringify(row));
const lines = doc => Array.from({length: doc.lines}, (_, i) => units(doc.line(i + 1).text));

try {
    const {load, pins, installed} = pinnedModules(archives, scratch);
    // The shared loader can download missing archives. Require local files first.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {htmlLanguage, html} = await load('@codemirror/lang-html');
    const {javascriptLanguage, typescriptLanguage, jsxLanguage, tsxLanguage} =
        await load('@codemirror/lang-javascript');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {parser: raw} = await load('@lezer/html');
    const {NodeProp, IterMode} = await load('@lezer/common');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {cursorSyntaxLeft, cursorSyntaxRight, selectParentSyntax} = await load('@codemirror/commands');
    const {insertBracket} = await load('@codemirror/autocomplete');
    const {Direction} = await load('@codemirror/view');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const expected = {'@codemirror/lang-html': '6.4.12', '@lezer/html': '1.3.13',
        '@codemirror/lang-javascript': '6.2.5', '@lezer/javascript': '1.5.7'};
    for (const [name, version] of Object.entries(expected)) assert.equal(pins.get(name).version, version);
    emit({pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    const parsers = Object.entries({
        JS: javascriptLanguage.parser, TS: typescriptLanguage.parser,
        JSX: jsxLanguage.parser, TSX: tsxLanguage.parser,
        Expression: javascriptLanguage.parser.configure({top: 'SingleExpression'}),
        Sheet: cssLanguage.parser, Styles: cssLanguage.parser.configure({top: 'Styles'}),
    });
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    tagNames.set(tags.constant(tags.className), 'className.constant');
    for (const [name, tag] of Object.entries(tags)) {
        if (typeof tag !== 'object') continue;
        for (const [modifier, apply] of [['definition', tags.definition], ['function', tags.function],
            ['special', tags.special], ['standard', tags.standard]]) {
            tagNames.set(apply(tag), `${name}.${modifier}`);
        }
    }
    tagNames.set(tags.function(tags.definition(tags.variableName)), 'variableName.definition.function');
    const compartment = new Compartment();
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function language([matchClosingTags, selfClosingTags]) {
        // Install the parser language only, not html()'s completion or input support.
        return html({matchClosingTags, selfClosingTags}).language;
    }
    function create(source, options = [true, false]) {
        return complete(EditorState.create({doc: Text.of(source), extensions: [
            compartment.of(language(options)), EditorState.lineSeparator.of('|'),
            htmlLanguage.data.of({probe: 'H'}), javascriptLanguage.data.of({probe: 'J'}),
            cssLanguage.data.of({probe: 'C'}),
        ]}));
    }
    function rows(tree, mode) {
        const result = [];
        let depth = 0;
        tree.iterate({mode, enter(node) {
            result.push([depth++, node.type.id, node.name, node.from, node.to]);
        }, leave() { depth--; }});
        return result;
    }
    function inspect(label, state, options = [true, false], detail = true, transition) {
        const doc = state.doc, source = doc.toString(), tree = syntaxTree(state);
        function query(run) {
            tree.resolve(0, 1);
            tree.resolveInner(0, 1);
            return run();
        }
        const mounts = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const {parser, overlay, bracketed} = mount;
            assert(!overlay || overlay.length === 1);
            const from = node.from + (overlay ? overlay[0].from : 0);
            const to = overlay ? node.from + overlay[0].to : node.to;
            const route = parsers.find(([, candidate]) => parser === candidate ||
                (parser.nodeSet === candidate.nodeSet && parser.top === candidate.top && parser.dialect === candidate.dialect))?.[0];
            assert(route, `unknown parser in ${label} at ${from}`);
            const syntax = rows(mount.tree);
            assert.deepEqual(syntax, rows(parser.parse(source.slice(from, to))));
            mounts.push({route, holder: node.name, range: [from, to], bracketed,
                ...(detail && {lines: lines(doc.slice(from, to)), syntax})});
        }});
        const dialect = (options[0] ? '' : 'noMatch ') + (options[1] ? 'selfClosing' : '');
        assert.deepEqual(rows(tree, IterMode.IgnoreMounts), rows(raw.configure({dialect: dialect.trim()}).parse(source)));
        const jsRegions = mounts.filter(m => m.route !== 'Styles' && m.route !== 'Sheet').map(m => m.range);
        for (const js of [javascriptLanguage, typescriptLanguage, jsxLanguage, tsxLanguage]) {
            assert.deepEqual(js.findRegions(state).map(span), jsRegions);
        }
        assert.deepEqual(cssLanguage.findRegions(state).map(span), mounts.filter(m =>
            m.route === 'Styles' || m.route === 'Sheet').map(m => m.range));
        const boundary = detail ? Array.from({length: doc.length + 1}, (_, at) => at) :
            [...new Set([0, doc.length, ...mounts.flatMap(m => m.range)])];
        const dataAt = (at, side) => query(() => {
            const [probe] = state.languageDataAt('probe', at, side);
            const [comments] = state.languageDataAt('commentTokens', at, side);
            assert.equal(javascriptLanguage.isActiveAt(state, at, side), probe === 'J');
            assert.equal(cssLanguage.isActiveAt(state, at, side), probe === 'C');
            assert.equal(htmlLanguage.isActiveAt(state, at, side), probe === 'H');
            return comments.block.open === '{/*' ? 'X' : probe;
        });
        const data = boundary.flatMap(at => [-1, 1].map(side => dataAt(at, side))).join('');
        const neutral = boundary.map(at => dataAt(at, 0)).join('');
        const result = {label, options, transition, lines: lines(doc), mounts, boundary, data, neutral};
        if (!detail) return emit(result);
        const highlights = [];
        highlightTree(tree, {style: set => set.map(tag => {
            assert(tagNames.has(tag), `unknown tag ${tag} in ${label}`);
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
        const points = [...new Set([...mounts.flatMap(({range: [from, to]}) => [from, from + 1, to - 1, to]),
            ...Array.from(source.matchAll(/[(){}\[\]<>]|value|return|color|😀/g), match => match.index)])]
            .filter(at => at >= 0 && at <= doc.length);
        const indent = [...new Set([...folds.map(([line]) => line[0]), ...points])].map(at =>
            [at, query(() => getIndentation(state, at)) ?? null]);
        const brackets = points.flatMap(at => [-1, 1].map(side => {
            const pos = at + Number(side < 0);
            const hit = query(() => matchBrackets(state, pos, side));
            return [pos, side, hit ? [span(hit.start), span(hit.end), hit.matched] : null];
        }));
        const selection = points.map(at => {
            const selected = state.update({selection: {anchor: at}}).state;
            function run(command, read) {
                let result = null;
                query(() => command({state: selected, textDirectionAt: () => Direction.LTR, dispatch(tr) {
                    result = read(tr.state.selection.main);
                }}));
                return result;
            }
            return [at, run(selectParentSyntax, span), run(cursorSyntaxLeft, r => r.head), run(cursorSyntaxRight, r => r.head)];
        });
        const quotes = Array.from(source.matchAll(/(['"`])a  b\1/g), hit => {
            const at = hit.index + 3;
            const selected = state.update({selection: {anchor: at}}).state;
            const result = query(() => insertBracket(selected, hit[1]));
            return [at, units(hit[1]), result ? [lines(result.newDoc), result.newSelection.main.head] : null];
        });
        emit({...result, highlights, folds, indent, brackets, selection, quotes});
    }

    const start = create(['<main><script onclick="go()">', ' function f(value) {',
        '  const raw = `a  b`; // \ud800\r\n😀', '  return {', '    value: "\udc00",', '  };', ' }',
        '</script><p onclick="return f(1)" style="color:red">x</p></main><script/>']);
    inspect('stored script and mixed mounts', start);
    const from = start.doc.toString().indexOf('go()');
    const insert = 'if (x) {| go()|}';
    const changed = complete(start.update({changes: {from, to: from + 4, insert}}).state);
    inspect('edit event across stored lines', changed, undefined, true, {edit: [from, from + 4, units(insert)]});
    const at = changed.doc.toString().indexOf('<script') + '<script'.length;
    const opaque = ' type=text/plain';
    const rerouted = complete(changed.update({changes: {from: at, insert: opaque}}).state);
    inspect('edit disables only the body mount', rerouted, undefined, true, {edit: [at, at, units(opaque)]});
    const reconfigure = [false, true];
    inspect('reconfigured', complete(rerouted.update({effects: compartment.reconfigure(language(reconfigure))}).state),
        reconfigure, true, {reconfigure: true});
    inspect('retained', start, undefined, true, {retained: true});

    for (const [label, source, options] of [
        ['expressions', ['<script type=IMPORTMAP>{', ' "imports": { "x": "/x" },',
            ' "extra": [true, 1, null]', '}</script>']],
        ['jsx and tsx', ['<script type=text/babel>const el = <div>', ' {value}', '</div></script>',
            '<script type=text/typescript-jsx>const x: T = <Widget arg={value}/>;</script>']],
        ['typescript first', ['<script type=text/typescript-jsx lang=ts>let value: number = 1;</script>']],
        ['events and quotes', [`<a onclick='f("a  b")' onkeydown=go(1) ONCLICK="f(2)" onerror="f(3)" onclick='' onload>x</a>`]],
        ['literal attribute units', ['<p onclick="return \u0027&rdquo;\ud800\u0027;\r', ' f(\u0027\udc00\u0027);">x</p>']],
        ['unterminated quote', ['<p onclick="call(\'a  b\')😀']],
        ['quote splits surrogate pair', ['<p onclick="😀']],
        ['quote only', ['<p onclick="']],
        ['unquoted at eof', ['<p onclick=f(1)']],
        ['empty body', ['<script></script>']],
        ['empty body with overlay', ['<script onload="f()"></script>']],
        ['empty script at eof', ['<script>']],
        ['unclosed script', ['<script> f(1)']],
        ['literal close delimiter', ['<script>f("</script>")</script>']],
        ['self-closing and mismatched tags', ['<main><script/><span onclick=f(1)></main>'], [false, true]],
    ]) inspect(label, create(source, options), options);

    const attributes = ['', ' TYPE=opaque', ' type=module', ' type=MoDuLe', ' type=text/javascript',
        ' type=text/x-javascript', ' type=Application/X-EcmaScript', ' type=application/ecmascript',
        ' type=text/typescript', ' type=text/TypeScript', ' lang=TS',
        ' type=text/jsx', ' type=text/babel', ' type=text/typescript-jsx', ' lang=ts type=text/babel',
        ' lang=ts type=importmap', ' type=text/javascript type=bad', ' type=bad type', ' type=application/json',
        ' type=application/LD+JSON', ' type="application/\ud800+json"', ' type=application/+json',
        ' type=SPECULATIONRULES', ' type="application/a\u2028b+json"', ' type="module\n"',
        ' type=" text/javascript"', ' type="text/javascript; charset=utf-8"', ' type=text/java&#115;cript',
        ' type=""', ' type="undefined"', ' type=text/plain', ' type=text/json', ' type=javascript', ' lang=weird'];
    for (const attrs of attributes) inspect(`MIME:${attrs.replaceAll(/[\ud800\u2028\n]/g, '?')}`,
        create([`<SCRIPT${attrs}>0</script>`]), undefined, false);
    const events = 'beforeunload copy cut dragstart dragover dragleave dragenter dragend drag paste focus blur change click load mousedown mouseenter mouseleave mouseup keydown keyup resize scroll unload';
    inspect('all stock events', create([`<a ${events.split(' ').map(name => `on${name}=go()`).join(' ')} oninput=go() OnClick=go()>`]),
        undefined, false);
    for (const [before, after] of [[1004, 0], [1005, 0], [1015, 0], [0, 1013], [0, 1014]]) {
        inspect(`buffer:${before}:${after}`, create([`<script ${' '.repeat(before)}>f()${' '.repeat(after)}</script>`]),
            undefined, false);
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
