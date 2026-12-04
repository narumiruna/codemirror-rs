// Run with Node and a directory of local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'usage: node html_raw_utf16_ranges.mjs <archive directory>');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'html-range-oracle.'));
try {
    const {pins, load} = pinnedModules(archives, scratch);
    for (const name of ['@lezer/html', '@lezer/common', '@lezer/lr', '@lezer/highlight']) {
        const base = name.split('/').at(-1);
        const archive = join(archives, name.replace('/', '__'), `${base}-${pins.get(name).version}.tgz`);
        assert.ok(existsSync(archive), `missing offline archive: ${archive}`);
    }
    const {parser} = await load('@lezer/html');

    function snapshot(dialect, strict, source, ranges) {
        let tree;
        try {
            tree = parser.configure({dialect, strict}).parse(source, [], ranges);
        } catch (error) {
            const match = /^No parse at (\d+)$/.exec(error.message);
            if (!(error instanceof SyntaxError) || !match) throw error;
            return {offset: Number(match[1])};
        }
        const nodes = [];
        let depth = 0;
        tree.iterate({
            enter(node) {
                nodes.push([depth++, node.type.id, node.name, node.from, node.to, node.type.isError]);
            },
            leave() { depth--; },
        });
        return {nodes};
    }

    function emit(name, pieces, dialect = '', gap = '😀--></script><br a="') {
        // The original input has a nonzero start, a suffix, and excluded
        // markup. This is a range parse, not a parse of concatenated pieces.
        const ranges = [];
        let source = '<ignored>😀';
        for (const piece of pieces) {
            const from = source.length;
            source += piece;
            ranges.push({from, to: source.length});
            source += gap;
        }
        source += '</ignored>';
        const row = {
            name,
            selfClosingTags: dialect.includes('selfClosing'),
            matchClosingTags: !dialect.includes('noMatch'),
            units: source.split('').map(ch => ch.charCodeAt(0)),
            ranges: ranges.map(({from, to}) => [from, to]),
        };
        for (const strict of [true, false]) {
            row[strict ? 'strict' : 'recovering'] = snapshot(dialect, strict, source, ranges);
        }
        console.log(JSON.stringify(row));
    }

    emit('tag starts and context names', ['<', 'A', 'bc>', 'text', '<', '/', 'a', 'BC', '>']);
    emit('foreign context and left-associated tag end', ['<S', 'vG', '>', '<p', 'ath/', '>', '</s', 'vg', '>']);
    emit('optional close on open and on ancestor close', ['<ul><l', 'i>hi<', 'l', 'i>bye<', '/', 'u', 'l>']);
    emit('mismatched close in noMatch dialect', ['<di', 'v>', '<', '/', 'i', '><p>', '\uDC00</p></div>'], 'noMatch');
    emit('selfClosing dialect', ['<cust', 'om/', '>', 'text'], 'selfClosing');
    emit('script raw body, newline, and closing delimiter', ['<scr', 'ipt>', '\uD800x\r', '\n</', 'sc', 'ript', '>']);
    emit('style and textarea', ['<style>', 'a{}', '<', '/', 'sty', 'le><textarea>', '\uDC00', '<', '/', 'text', 'area', '>']);
    emit('empty script close prefix and split tag end', ['<script><', '/', 'scr', 'ipt', '>']);
    emit('raw EOF after selected units only', ['<script>', '😀\uD800', 'x']);
    emit('comment content and closing delimiter', ['<!', '-', '-abc\uD800', '-', '-', '>', '<b></b>']);
    emit('empty comment content with split delimiter', ['<!--', '-', '-', '>']);
    emit('comment EOF', ['<!--\uDC00', '😀']);
    emit('attribute name and values, entity and split surrogate', ['<a x-', 'key="\uD83D', '\uDE00 &a', 'mp;', '\uD800" b=', 'x', '\uDC00>', '</a>']);
    emit('case conversion of a split surrogate in a name', ['<a\uD801', '\uDC00></A\uD801', '\uDC28>']);
    emit('distinguish lone units in tag context', ['<a\uD800>', '</', 'A\uDC00>']);
    emit('strict error at seam before ancestor close', ['<section><span>', '<', '/sec', 'tion>']);
    emit('strict error at EOF with split attribute', ['<a x="', '\uD800']);
    emit('long gap splits a raw close and comment close', ['<script>x<', '/scr', 'ipt><!--x-', '-', '>'], '', 'x'.repeat(32));
    emit('adjacent selected ranges', ['<', 'b', '>', '</b>'], '', '');
    emit('empty selection', []);
    emit('single empty range', ['']);
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
