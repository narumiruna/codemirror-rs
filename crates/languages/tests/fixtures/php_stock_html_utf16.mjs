// node php_stock_html_utf16.mjs <offline archive root> > php_stock_html_utf16.jsonl
// Parses source text and queries editor state. Does not execute PHP or HTML.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'php-stock-html.'));
const units = text => text.split('').map(ch => ch.charCodeAt(0));
const range = r => [r.from, r.to];
const emit = row => console.log(JSON.stringify(row));
try {
    const {pins, installed, load} = pinnedModules(archives, scratch);
    // Fail closed before the shared SHA512 loader can download anything.
    for (const {name, version} of pins.values()) {
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert.ok(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {php, phpLanguage} = await load('@codemirror/lang-php');
    const {htmlLanguage} = await load('@codemirror/lang-html');
    const {EditorState, Text} = await load('@codemirror/state');
    const {foldable, forceParsing, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {selectParentSyntax} = await load('@codemirror/commands');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const names = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    emit({kind: 'pins', pins: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return [name, version, integrity];
    })});

    const stock = php().language;
    const modes = {
        stock, bare: phpLanguage, program: php({plain: true}).language,
        strict: stock.configure({strict: true}),
    };
    function complete(state) {
        const view = {state, dispatch(spec) { this.state = this.state.update(spec).state; }};
        assert.ok(forceParsing(view, state.doc.length, 5000));
        return view.state;
    }
    function create(lines, mode) {
        // Use the actual stock parser, but not support/input/completion extensions.
        const state = complete(EditorState.create({doc: Text.of(lines), extensions: [
            EditorState.lineSeparator.of('|'), modes[mode],
            htmlLanguage.data.of({probe: 'html'}), phpLanguage.data.of({probe: 'php'}),
        ]}));
        assert.deepEqual(state.doc.toJSON(), lines);
        return state;
    }
    function nodes(tree, origin) {
        const rows = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts,
            enter(n) { rows.push([depth++, n.type.id, n.name, n.from + origin, n.to + origin]); },
            leave() { depth--; },
        });
        return rows;
    }
    function snapshot(state, mode) {
        const tree = syntaxTree(state);
        assert.equal(tree.length, state.doc.length);
        const mount = tree.prop(NodeProp.mounted);
        const ranges = mount ? mount.overlay.map(range) : [];
        const near = new Set([0, state.doc.length]);
        for (const [from, to] of ranges) {
            for (const at of [from - 1, from, from + 1, to - 1, to, to + 1]) {
                if (at >= 0 && at <= state.doc.length) near.add(at);
            }
        }
        for (let at = 0, source = state.doc.toString(); at < source.length; at++) {
            const code = source.charCodeAt(at);
            if (code >= 0xd800 && code <= 0xdfff) near.add(at);
        }
        const probes = [...near].sort((a, b) => a - b).map(at => [at, [-1, 1].map(side => [
            htmlLanguage.isActiveAt(state, at, side), phpLanguage.isActiveAt(state, at, side),
            state.languageDataAt('probe', at, side), state.languageDataAt('wordChars', at, side),
        ])]);
        const highlights = [];
        highlightTree(tree, {style(list) {
            return list.map(tag => {
                assert.ok(names.has(tag), `unknown highlight tag: ${tag}`);
                return names.get(tag);
            }).join(' ') || null;
        }}, (from, to, style) => {
            const last = highlights.at(-1);
            if (last && last[1] === from && last[2] === style) last[1] = to;
            else highlights.push([from, to, style]);
        });
        const folds = [], indents = [], brackets = [];
        for (let n = 1; n <= state.doc.lines; n++) {
            const {from, to} = state.doc.line(n);
            // Each query starts with a fresh cursor cache. Earlier lookups in
            // Lezer can keep a host cursor instead of returning to the overlay.
            const fold = foldable(create(state.doc.toJSON(), mode), from, to);
            folds.push(fold ? range(fold) : null);
            indents.push(getIndentation(create(state.doc.toJSON(), mode), from));
        }
        for (const [, , name, from, to] of mount ? nodes(mount.tree, ranges[0][0]) : []) {
            if (name !== 'TagName') continue;
            for (const [at, side] of [[from, 1], [to, -1]]) {
                const match = matchBrackets(create(state.doc.toJSON(), mode), at, side);
                brackets.push([at, side, match ? [range(match.start), match.end ? range(match.end) : null, match.matched] : null]);
            }
        }
        const parents = mount ? [...near].sort((a, b) => a - b).map(at => {
            const selected = create(state.doc.toJSON(), mode).update({selection: {anchor: at}}).state;
            let result = null;
            selectParentSyntax({state: selected, dispatch(tr) { result = range(tr.state.selection.main); }});
            return [at, result];
        }) : [];
        return {host: nodes(tree, 0), ranges, html: mount ? nodes(mount.tree, ranges[0][0]) : null,
            htmlRegions: htmlLanguage.findRegions(state).map(range), phpRegions: phpLanguage.findRegions(state).map(range), probes,
            highlights, folds, indents, brackets, parents};
    }

    const edit = '<?php echo "\uDC00"; ?>';
    const split = ['<?php echo "\uD800"; ?><bo<?php echo 0; ?>x x="a\uD83D<?php echo 1; ?>\uDE00\uD800\r',
        '\uDC00 &am<?= 2 ?>p;">\ntext', '</bo<?php echo 3; ?>x><?php echo 4; ?>'];
    for (const [name, mode, lines, replace] of [
        ['split tags, attribute, entity and UTF-16 halves', 'stock', split, '<bo'],
        ['same source without base', 'bare', split],
        ['all Text, nested PHP block, and noMatch', 'stock', ['<section>', '<?php if ($ok) { ?>',
            '  <div>\uD800', '    a\r\nb\uDC00', '  </b>', '<?php } ?>', '</section>'], '    a'],
        ['whole HTML', 'stock', ['<!-- \uD800 -->', '<p>x\uDC00</p>']],
        ['empty', 'stock', ['']],
        ['PHP only', 'stock', ['<?php echo "\uDC00"; ?>']],
        ['Program has no overlay', 'program', ['echo "<p>\uD800</p>";']],
        ['strict PHP keeps permissive HTML', 'strict', ['<?php echo 1; ?><p title="broken<?php echo 2; ?>']],
    ]) {
        const state = create(lines, mode), tree = syntaxTree(state), before = snapshot(state, mode);
        let update = null;
        if (replace !== undefined) {
            const from = state.doc.toString().indexOf(replace);
            assert.ok(from >= 0);
            const to = from + replace.length;
            const next = complete(state.update({changes: {from, to, insert: Text.of([edit])}}).state);
            update = {from, to, insert: units(edit), lines: next.doc.toJSON().map(units), result: snapshot(next, mode)};
            assert.equal(syntaxTree(state), tree);
            assert.deepEqual(state.doc.toJSON(), lines);
            assert.deepEqual(snapshot(state, mode), before);
        }
        emit({kind: 'state', name, mode, lines: lines.map(units), before, update});
    }

    const start = ['<b>😀</b>', '<?php echo "\uDC00"; ?>', '<em>x</em><?php echo 0; ?>'];
    const invalid = ['<b>😀</b>', '<?php echo "\uDC00" + ; ?>', '<em>x</em><?php echo 0; ?>'];
    function failure(run) {
        let offset;
        assert.throws(run, error => {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) return false;
            offset = Number(match[1]);
            return true;
        });
        return offset;
    }
    const retained = create(start, 'strict'), tree = syntaxTree(retained), before = snapshot(retained, 'strict');
    const initial = failure(() => create(invalid, 'strict'));
    const update = failure(() => complete(retained.update({changes: {
        from: 0, to: retained.doc.length, insert: Text.of(invalid),
    }}).state));
    assert.equal(syntaxTree(retained), tree);
    assert.deepEqual(snapshot(retained, 'strict'), before);
    emit({kind: 'strict', start: start.map(units), invalid: invalid.map(units), initial, update, before});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
