// node stylesheet_recovery_boundaries.mjs target/cm-reference/archives
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';

const dir = mkdtempSync(join(tmpdir(), 'stylesheet-boundaries-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), dir, {offline: true});
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {lessLanguage} = await load('@codemirror/lang-less');
    const {sass} = await load('@codemirror/lang-sass');
    const {TreeFragment} = await load('@lezer/common');
    const parsers = {css: cssLanguage.parser, styles: cssLanguage.parser.configure({top: 'Styles'}),
        less: lessLanguage.parser, scss: sass().language.parser, sass: sass({indented: true}).language.parser};
    const logical = s => s.replaceAll('\r\n', '\n');
    function snapshot(source, tree) {
        const {byteAt} = projectedOffsets(source);
        const nodes = [];
        let depth = 0;
        tree.iterate({enter(n) { nodes.push([n.name, byteAt(n.from), byteAt(n.to), depth++]); }, leave() { depth--; }});
        return nodes;
    }
    // Capture the entire tree without copying long runs of padding into the fixture.
    function capture(dialect, head, count, tail, edits = []) {
        const parser = parsers[dialect], doc = head + ' '.repeat(count) + tail;
        const source = logical(doc), tree = parser.parse(source), before = snapshot(doc, tree);
        const forks = [];
        const parts = function* (tree) {
            for (const child of tree.children ?? []) { yield child; yield* parts(child); }
        };
        const oldParts = new Set(parts(tree));
        for (const [at, del, insert, probe] of edits) {
            const from = logical(doc.slice(0, at)).length;
            const edited = doc.slice(0, at) + insert + doc.slice(at + del);
            const changes = [{fromA: from, toA: from + del, fromB: from, toB: from + insert.length}];
            const fragments = TreeFragment.applyChanges(TreeFragment.addTree(tree), changes);
            const next = parser.parse(logical(edited), fragments), after = snapshot(edited, next);
            assert.deepEqual(after, snapshot(edited, parser.parse(logical(edited))));
            if (probe === 'tail' && dialect !== 'styles')
                assert([...parts(next)].some(part => oldParts.has(part)), `${dialect}: no shared reference fragment`);
            forks.push({at: Buffer.byteLength(doc.slice(0, at)), del, insert, probe, after});
        }
        console.log(JSON.stringify({dialect, head, count, tail, before, forks}));
    }
    for (const size of [65535, 65536, 65537]) {
        for (const [dialect, head, tail] of [
            ['styles', 'width: 2px +', ''], ['css', 'a[data', '{ color:red; }'],
            ['less', '/*', '*/ a { width: @theme[key; color:red; }'],
            ['scss', '/*', '*/ a { width: 1px + ; height: 2px; }'],
            ['sass', '/*', '*/\n.a\n  width: 1px + \n  height: 2px'],
        ]) capture(dialect, head, size - head.length - tail.length, tail);
    }
    capture('less', '', 256 * 1024, '.a { width: @theme[key; color:red; }');
    capture('scss', '', 1024 * 1024 + 1, '');
    // An inserted Sass indent has zero width. A real one counts units, not
    // UTF-8 bytes. Check both on a partial dedent and after a repair edit.
    for (const space of [' ', '\u2002']) {
        const source = `a{ b\r\n${space}${space}c\r\n${space}x: 2\r\n`;
        capture('sass', source, 0, '}', [[source.indexOf('x:'), 0, space]]);
    }
    for (const dialect of Object.keys(parsers)) {
        // The first rule is malformed. Let recovery converge before a real
        // item ends, then change the tail twice from the same completed tree.
        const head = dialect === 'sass' ? '.bad\r\n  width: fn(1px + )\r\n  height: 2px\r\n.keep\r\n  color: red\r\n' :
            dialect === 'styles' ? 'width: fn(1px + ) 0 1 2 3 4; color: red;\r\n' :
                '.bad { width: fn(1px + ); height: 2px; }\r\n.keep { color: red; }\r\n';
        const start = head + '/*猫😀', count = 4800;
        const tail = '*/\r\n' + (dialect === 'sass' ? '.tail\r\n  color: red' : dialect === 'styles' ? 'color: red;' : '.tail { color: red; }');
        const at = start.length + count + tail.indexOf('red');
        // Third edit invalidates the captured token's lookahead at the first
        // item end. The original snapshot must remain available to both forks.
        const early = dialect === 'sass' ? head.indexOf('\r\n.keep') : head.indexOf(dialect === 'styles' ? ';' : '}');
        const edge = dialect === 'sass' ? head.indexOf('.keep') :
            dialect === 'css' ? head.lastIndexOf('}') + 1 : early + 1;
        const next = edge + (head.startsWith('\r\n', edge) ? 2 : 1);
        capture(dialect, start, count, tail, [[at, 3, 'blue', 'tail'], [at, 3, 'green', 'tail'],
            [early, 0, ' ', 'inside'], [edge, 0, ' ', 'edge'], [next, 0, ' ', 'after']]);
    }
} finally { rmSync(dir, {recursive: true, force: true}); }
