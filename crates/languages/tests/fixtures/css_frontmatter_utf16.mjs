// node css_frontmatter_utf16.mjs <local npm archives> > css_frontmatter_utf16.jsonl
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'css-frontmatter-'));
const emit = row => console.log(JSON.stringify(row));
const units = text => text == null ? null : text.split('').map(ch => ch.charCodeAt(0));
const span = range => range ? [range.from, range.to] : null;
const now = Date.now;
try {
    const {load, pins, installed} = pinnedModules(archives, scratch, {offline: true});
    for (const {name, version} of pins.values()) {
        const file = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(file), `missing offline archive: ${file}`);
    }
    const {css, cssLanguage, cssCompletionSource} = await load('@codemirror/lang-css');
    const {yamlFrontmatter, yamlLanguage} = await load('@codemirror/lang-yaml');
    const {Compartment, EditorState, Text} = await load('@codemirror/state');
    const {CompletionContext} = await load('@codemirror/autocomplete');
    const {defineLanguageFacet, foldable, foldNodeProp, forceParsing, getIndentation, indentNodeProp,
        languageDataProp, syntaxTree, syntaxTreeAvailable} = await load('@codemirror/language');
    const {IterMode} = await load('@lezer/common');
    const {highlightTree, styleTags, tags} = await load('@lezer/highlight');
    const samples = ['', '-', '--', 'a', '-a', '--a', '--é', '--😀', '😀', '\ud800', '}'];
    const styleKeys = ['color', 'WebkitTransform', 'cssText', 'cssFloat', '--\ud800', '--😀'];
    // Keep the first properties() call headless, then provide a fixed style object.
    const properties = () => {
        globalThis.document = {body: {style: Object.assign(Object.create({WebkitTransform: ''}),
            Object.fromEntries(styleKeys.filter(key => key !== 'WebkitTransform').map(key => [key, ''])))}};
    };
    const alternate = defineLanguageFacet({probe: 'alternate'});
    const marked = cssLanguage.configure({props: [
        languageDataProp.add(type => type.isTop ? alternate : undefined),
        styleTags({StringLiteral: tags.labelName}),
        foldNodeProp.add({Block: node => ({from: node.firstChild.to + 1, to: node.lastChild.from})}),
        indentNodeProp.add({Declaration: cx => cx.baseIndent + 4}),
    ]});
    const noData = cssLanguage.configure({props: [
        languageDataProp.add(type => type.isTop ? null : undefined),
    ]});
    const modes = {stock: cssLanguage, marked, noData};
    const parser = mode => yamlFrontmatter({content: modes[mode]});
    const support = css().support;
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    names.set(tags.constant(tags.className), 'className.constant');
    const highlight = (tree, scope) => {
        const runs = [];
        highlightTree(tree, {scope, style: list => list.map(tag => {
            assert(names.has(tag), `unknown tag: ${tag}`);
            return names.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            const prev = runs.at(-1);
            if (prev && prev[1] === from && prev[2] === style) prev[1] = to;
            else runs.push([from, to, style]);
        });
        return runs;
    };
    const ensure = state => {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert(forceParsing(view, state.doc.length, 5000));
        assert(syntaxTreeAvailable(view.state, state.doc.length));
        return view.state;
    };
    const call = (source, state, pos, explicit) => source(new CompletionContext(state, pos, explicit));
    const sources = (state, pos, side) => {
        const list = state.languageDataAt('autocomplete', pos, side);
        assert(list.every(source => source === cssCompletionSource));
        return list;
    };
    const optionsByKey = new Map();
    const query = (state, pos, expectedKey, direct = false) => {
        const before = sources(state, pos, -1), after = sources(state, pos, 1);
        const source = direct ? cssCompletionSource : before[0];
        const results = [false, true].map(explicit => {
            const result = source ? call(source, state, pos, explicit) : null;
            if (!result) return null;
            const again = call(source, state, pos, explicit);
            assert.equal(result.to, undefined);
            assert.equal(result.filter, undefined);
            const options = result.options.map(({label, type, apply}) => [units(label), type, units(apply)]);
            if (expectedKey) {
                if (!optionsByKey.has(expectedKey)) {
                    optionsByKey.set(expectedKey, result.options);
                    emit({fixed: expectedKey, options});
                }
                if (expectedKey !== 'headless') assert.equal(optionsByKey.get(expectedKey), result.options);
            }
            return {from: result.from, shared: result.options === again.options,
                valid: samples.map(s => result.validFor.test(s)),
                ...(expectedKey ? {fixed: expectedKey} : {options})};
        });
        return {pos, before: before.length, after: after.length, results, ...(direct ? {direct} : {})};
    };
    const snapshot = (state, mode) => {
        const tree = syntaxTree(state), mounts = {}, folds = [], indents = [];
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            if (node.name === 'FrontmatterContent' || node.name === 'Body') mounts[node.name] = span(node);
        }});
        for (let n = 1; n <= state.doc.lines; n++) {
            const line = state.doc.line(n);
            folds.push(span(foldable(state, line.from, line.to)));
            indents.push(getIndentation(state, line.from) ?? null);
        }
        const points = new Set([0, state.doc.length]);
        for (const [from, to] of Object.values(mounts)) for (const pos of [from - 1, from, from + 1, to - 1, to]) {
            if (pos >= 0 && pos <= state.doc.length) points.add(pos);
        }
        const raw = state.doc.toString();
        for (const match of raw.matchAll(/😀/g)) points.add(match.index + 1);
        const data = Array.from(points, pos => [pos, [-1, 1].map(side => [
            cssLanguage.isActiveAt(state, pos, side), yamlLanguage.isActiveAt(state, pos, side),
            state.languageDataAt('commentTokens', pos, side).map(value => value.line ?? [value.block.open, value.block.close]),
            state.languageDataAt('wordChars', pos, side), state.languageDataAt('probe', pos, side),
            sources(state, pos, side).length,
        ])]);
        const root = modes[mode].parser.nodeSet.types.find(type => type.name === 'StyleSheet');
        return {mounts, folds, indents, highlights: highlight(tree),
            scoped: highlight(tree, type => type === root), data, regions: cssLanguage.findRegions(state).map(span)};
    };
    emit({pins: Array.from(installed.keys()).sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    }), samples: samples.map(units), styleKeys: styleKeys.map(units)});
    Date.now = () => 1;

    const header = ['---', 'title: "😀\ud800"', '---'];
    const separator = '|\r\n|';
    const make = (lines, extensions) => ensure(EditorState.create({doc: Text.of(lines),
        extensions: [EditorState.lineSeparator.of(separator), extensions]}));
    const cssLines = ['/*😀\ud800\r\udc00*/', '@keyframes slide {', '  from {', '    --Tone: "😀";',
        '    width:', '      calc(1px + 2px);', '  }', '}', 'a {', '  color: var(--Tone);', '}'];
    const slot = new Compartment(), binding = new Compartment();
    const lines = [...header, ...cssLines];
    let state = make(lines, [slot.of(parser('stock')), binding.of(support)]);
    const original = state;
    const update = spec => state = ensure(state.update(spec).state);
    const emitState = (step, mode, change = null, bindingOn = true) => {
        const pos = state.doc.toString().lastIndexOf('--Tone') + 3;
        emit({step, mode, change, bindingOn, lines: state.doc.toJSON().map(units),
            snapshot: snapshot(state, mode), query: query(state, pos, undefined, true)});
    };
    emitState('initial', 'stock');
    const headerCut = state.doc.toString().indexOf('😀');
    update({changes: {from: headerCut, to: headerCut + 1, insert: 'a😀'}});
    emitState('header edit splits a surrogate pair', 'stock', [headerCut, headerCut + 1, units('a😀')]);
    const bodyCut = state.doc.toString().indexOf('"😀"') + 1;
    update({changes: {from: bodyCut, to: bodyCut + 1, insert: 'z'}, effects: slot.reconfigure(parser('marked'))});
    emitState('body edit and configured rows', 'marked', [bodyCut, bodyCut + 1, units('z')]);
    update({effects: slot.reconfigure(parser('noData'))});
    emitState('clear CSS root data', 'noData');
    update({effects: [slot.reconfigure(parser('stock')), binding.reconfigure([])]});
    emitState('stock parser without support', 'stock', null, false);
    update({effects: binding.reconfigure(support)});
    emitState('reattach support', 'stock');
    state = original;
    emitState('retained original', 'stock');

    function sample(name, input, {key, padding = 0, services = false, edit = false} = {}) {
        const at = input.join('\n').indexOf('¦');
        assert(at >= 0);
        const lines = input.map(line => line.replace('¦', ''));
        const padded = lines.slice();
        if (padding) padded[header.length] = '/*' + 'x'.repeat(padding) + '*/' + padded[header.length];
        const state = make(padded, yamlFrontmatter({content: css()}));
        const pos = at + (padding ? padding + 4 : 0);
        const result = query(state, pos, key);
        const extra = {};
        if (services) extra.snapshot = snapshot(state, 'stock');
        if (edit) {
            const from = state.doc.toString().indexOf('--A') + 2, to = from + 1, insert = 'B';
            const moved = ensure(state.update({changes: {from, to, insert}}).state);
            extra.edit = {change: [from, to, units(insert)], query: query(moved, pos)};
            assert.deepEqual(query(state, pos), result);
        }
        if (name.startsWith('variables are confined')) {
            assert.deepEqual(result.results[0].options.map(option => option[0]),
                ['--😀', '--\ud800', '--Tone', '--later'].map(units));
        }
        emit({name, lines: lines.map(units), padding, query: result, ...extra});
    }
    sample('headless property', [...header, 'a { col¦or: red; }'], {key: 'headless'});
    properties();
    sample('property snapshot', [...header, 'a { col¦or: red; }'], {key: 'property'});
    sample('property snapshot in an explicit gap', [...header, 'a { ¦ }'], {key: 'property'});
    sample('value after colon', [...header, 'a { color:¦ red; }'], {key: 'value'});
    sample('pseudo name', [...header, 'a:hov¦er {}'], {key: 'pseudo'});
    sample('start of body is right-sided only', [...header, '¦article {}'], {services: true});
    sample('left side at end of first token', [...header, 'article¦ {}'], {key: 'tag'});
    sample('left side enters at body EOF', [...header, '@custom¦'], {key: 'atRule'});
    sample('inside header pair', ['---', 'title: "\ud83d¦\ude00\ud800"', '---', 'article {}']);
    sample('closing fence', ['---', header[1], '--¦-', 'article {}']);
    sample('end of closing fence', ['---', header[1], '---¦', 'article {}']);
    sample('empty body', [...header, '¦'], {services: true});
    sample('closing fence at EOF without a body line', ['---', header[1], '---¦']);
    sample('no front matter', ['ar¦ticle {}'], {key: 'tag', services: true});
    sample('unfinished block fold', [...header, 'a {', '  color: #abc;¦'], {services: true});
    sample('stored break, not rendered separator', [...header, '/*\ud800\r\udc00*/', 'sec¦tion {}'], {key: 'tag'});
    sample('embedded LF is a content unit', [...header, 'a {\n  color: #abc;\n}¦'], {services: true});
    sample('variables are confined to CSS AST and scanned in order', [...header,
        'a {', '  --😀: red;', '  --\ud800: blue;', '  --Tone: red; --Tone: green;',
        '  color: var(--\ud83d¦\ude00); --later: red;', '}']);
    const v = 'a { --A: red; color: var(--A¦); }';
    for (const len of [4096, 4097]) {
        sample(`body cutoff at ${len}, not outer length`, [...header, v],
            {padding: len - v.length - 3, edit: len === 4097});
    }
} finally {
    Date.now = now;
    rmSync(scratch, {recursive: true, force: true});
}
