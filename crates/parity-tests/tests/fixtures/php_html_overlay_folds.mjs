// node crates/parity-tests/tests/fixtures/php_html_overlay_folds.mjs <pinned-archive-directory>
// Run with curl disabled; every package, including dependencies, is checked against its SHA-512 pin.
import assert from 'node:assert/strict';
import {existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'expected a directory of local npm archives');
const root = mkdtempSync(join(tmpdir(), 'cm-php-html-overlay-folds.'));
try {
    const {load, pins, installed} = pinnedModules(resolve(process.argv[2]), root);
    const {php} = await load('@codemirror/lang-php');
    const {foldable} = await load('@codemirror/language');
    const {EditorState} = await load('@codemirror/state');
    assert(!existsSync(join(root, 'archives')), 'all archives must be local');
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    const create = doc => EditorState.create({doc, extensions: php()});
    function folds(state, source) {
        const {byteAt} = projectedOffsets(source);
        return Array.from({length: state.doc.lines}, (_, i) => {
            const {from, to} = state.doc.line(i + 1);
            const fold = foldable(state, from, to);
            return fold ? [byteAt(fold.from), byteAt(fold.to)] : null;
        });
    }

    for (const [name, left, optionalInsert, right = ''] of [
        ['PHP gap is the entire body', '🦀\r\n<section><?= $title', '\r\n ', '?></section>'],
        ['element body continues after gap', '<main>é<?php\n  echo $a;\n?>\n  <p>ok</p>\n</main>'],
        ['gap immediately before explicit close', '<main>é<?= $title\n ?></main>'],
        ['gap immediately before implicit close', '<ul>\n<li>é<?= $title\n ?><li>two\n</ul>'],
        ['inner fold starts on a line that began in PHP', '<main><?= $title\n ?><p>é\nmore</p></main>'],
        ['mounted array opener at PHP seam', '舟\r\n<script>\r\nconst items = [<?= $n ?>1,\r\n2\r\n];\r\n</script>'],
        ['mounted array end at PHP seam', '<script>\nconst items = [1<?= $n\n ?>];\n</script>'],
        ['PHP block contains HTML folds', '<?php if ($ok) { ?>\n<section>\ntext\n</section>\n<?php } ?>'],
        ['no HTML beyond trailing gap', '<main>text<?=\n $title ?>'],
        ['no HTML before leading gap', '<?= $title\n ?><main>text\nmore</main>'],
        ['HTML without a gap', '<main>\n <p>é\nmore</p>\n</main>'],
        ['PHP without HTML', '<?php if ($ok) {\n  work();\n} ?>'],
    ]) {
        const source = left + right;
        const state = create(source);
        const before = folds(state, source);
        const row = {name, source, before};
        if (optionalInsert !== undefined) {
            const insert = optionalInsert;
            const from = projectedOffsets(left).units;
            const next = left + insert + right;
            const edited = state.update({changes: {from, insert}}).state;
            const after = folds(edited, next);
            assert.deepEqual(after, folds(create(next), next), name);
            const repaired = edited.update({changes: {from, to: from + projectedOffsets(insert).units}}).state;
            assert.deepEqual(folds(repaired, source), before, name);
            row.edit = {at: Buffer.byteLength(left), insert, after};
        }
        console.log(JSON.stringify(row));
    }
} finally {
    rmSync(root, {recursive: true, force: true});
}
