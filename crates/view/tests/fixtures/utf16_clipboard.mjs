// node crates/view/tests/fixtures/utf16_clipboard.mjs /tmp/java-assigned-pins.10yGCH
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {appendFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

const {packages, runtimeDependencies, referenceDependencies} = JSON.parse(readFileSync(
    new URL('../../../../docs/codemirror-upstream.json', import.meta.url),
));
const pins = new Map([...packages, ...runtimeDependencies, ...referenceDependencies].map(p => [p.name, p]));
const archives = process.argv[2];
assert.ok(archives, 'pass the local archive directory');
assert.equal(pins.get('@codemirror/view').version, '6.44.0');
assert.equal(pins.get('@codemirror/state').version, '6.7.6');
const root = mkdtempSync(join(tmpdir(), 'stock-view-clipboard-'));
try {
    const installed = new Set();
    function install(name) {
        if (installed.has(name)) return;
        const pin = pins.get(name);
        const archive = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${pin.version}.tgz`);
        const digest = createHash('sha512').update(readFileSync(archive)).digest('base64');
        assert.equal(`sha512-${digest}`, pin.integrity, name);
        const dir = join(root, 'node_modules', name);
        mkdirSync(dir, {recursive: true});
        execFileSync('tar', ['-xf', archive, '--strip-components=1', '-C', dir]);
        const pkg = JSON.parse(readFileSync(join(dir, 'package.json')));
        assert.deepEqual([pkg.name, pkg.version], [name, pin.version]);
        installed.add(name);
        for (const dep of Object.keys(pkg.dependencies ?? {})) install(dep);
    }
    install('@codemirror/view');
    const path = name => join(root, 'node_modules/@codemirror', name, 'dist/index.js');
    // Export the stock functions without changing their bodies. No browser is used.
    appendFileSync(path('view'), '\nexport {copiedRange, doPaste, handlers, lastLinewiseCopy};\n');
    const stock = await import(pathToFileURL(path('view')));
    const {copiedRange, doPaste, handlers, EditorView} = stock;
    const {EditorSelection: S, EditorState, Prec, Text, Transaction} = await import(pathToFileURL(path('state')));
    const output = fn => EditorView.clipboardOutputFilter.of(fn);
    const input = fn => EditorView.clipboardInputFilter.of(fn);
    const custom = EditorState.lineSeparator.of('||');
    const readonly = EditorState.readOnly.of(true);
    const cursor = (pos, assoc = 0) => S.cursor(pos, assoc);
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i)).join(',');
    const row = (...fields) => console.log(fields.join('\t'));

    function makeView(lines, ranges, main = 0, extensions = []) {
        const contentDOM = {};
        return {
            state: EditorState.create({doc: Text.of(lines), selection: S.create(ranges, main),
                extensions: [EditorState.allowMultipleSelections.of(true), ...extensions]}),
            contentDOM, observer: {selectionRange: {anchorNode: contentDOM}},
            dispatch(...specs) {
                assert.equal(this.tr, undefined);
                this.onDispatch?.();
                this.tr = this.state.update(...specs);
                this.state = this.tr.state;
            },
        };
    }
    function txnRow(name, {tr, state}) {
        if (!tr) return row(name, '-');
        const sel = state.selection;
        const ranges = sel.ranges.map(r => [r.anchor, r.head, r.assoc].join(':')).join(',');
        row(name, state.doc.toJSON().map(units).join('/'), `${sel.mainIndex}:${ranges}`,
            Number(!!tr.selection), tr.annotation(Transaction.userEvent), Number(tr.scrollIntoView));
    }
    function copy(name, view, type = 'copy') {
        const candidate = copiedRange(view.state);
        const handled = !!candidate.text || candidate.linewise;
        const previous = stock.lastLinewiseCopy;
        const remembered = handled ? candidate.linewise ? candidate.text : null : previous;
        let written;
        view.onDispatch = () => {
            assert.equal(stock.lastLinewiseCopy, remembered, 'memory is set before cut dispatch');
            assert.equal(written, undefined, 'cut dispatch precedes clipboard write');
        };
        assert.equal(handlers[type](view, {type, clipboardData: {
            clearData() {}, setData(format, text) { assert.equal(format, 'text/plain'); written = text; },
        }}), handled);
        assert.equal(stock.lastLinewiseCopy, remembered);
        assert.equal(written, handled ? candidate.text : undefined);
        if (handled) row(name, units(written), candidate.ranges.map(r => `${r.from}:${r.to}`).join(','), Number(candidate.linewise));
        else row(name, '-');
        if (type === 'cut') txnRow(`${name}-cut`, view);
    }
    function paste(name, view, text) {
        // Exercise the read-only check at the handler boundary, not in doPaste.
        if (view.state.readOnly) assert.equal(handlers.paste(view, {}), true);
        else doPaste(view, text);
        txnRow(name, view);
    }

    copy('mixed', makeView(['A\ud83d\udca9BC\r\n', 'M\udc00N'], [S.range(2, 1), cursor(4, 1), S.range(10, 5)], 2,
        [custom, output(s => s + 'L'), Prec.high(output(s => s + 'H'))]), 'cut');
    copy('line-cut', makeView(['ab\r\n', '', 'skip', 'z', ''], [cursor(0, -1), cursor(2, 1), cursor(5), cursor(13)], 1, [custom]), 'cut');

    copy('three-lines', makeView(['\ud800', 'b', 'c'], [cursor(0), cursor(2), cursor(4)]));
    paste('duplicate-target', makeView(['abcd', 'ef'], [cursor(1, 1), cursor(3, 1), cursor(6, 1)], 1,
        [input(s => s.slice(0, -1))]), '\ud800\r\nb\rc!');
    paste('default', makeView(['ab', 'cd'], [S.range(1, 0), S.range(4, 5)]), '\ud800\r\nb\rc');
    paste('by-line', makeView(['abcdef'], [cursor(0), S.range(4, 2)], 1,
        [custom, input(s => s + '\n\udfff'), Prec.high(input(s => s + '||'))]), '\ud800\r');

    copy('configured-lines', makeView(['a', 'b'], [cursor(0), cursor(2)], 0, [custom]));
    paste('configured-miss', makeView(['xx', 'yy'], [cursor(1), cursor(4)], 0, [custom]), 'a||b');
    copy('configured-one', makeView(['a'], [cursor(0)], 0, [custom, output(s => s + '|')]));
    paste('configured-hit', makeView(['X\r\nYZ', 'ab'], [cursor(3, 1), cursor(4, 1)], 1, [custom]), 'a|');

    copy('empty-line', makeView([''], [cursor(0)], 0, [readonly]), 'cut');
    paste('read-only-paste', makeView(['q'], [cursor(0)], 0, [readonly, input(() => assert.fail())]), 'z');
    copy('declined', makeView(['q'], [S.range(0, 1)], 0, [output(() => '')]), 'cut');
    paste('empty-linewise', makeView(['ab'], [cursor(1)]), '');
    copy('ordinary', makeView(['q'], [S.range(0, 1)]));
    paste('empty-ordinary', makeView(['ab'], [cursor(1)]), '');
    copy('empty-writable', makeView([''], [cursor(0)]), 'cut');
} finally {
    rmSync(root, {recursive: true, force: true});
}
