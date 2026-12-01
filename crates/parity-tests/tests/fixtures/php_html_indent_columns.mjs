// Replay from the repository root with Node and local SHA-512-pinned npm archives.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, symlinkSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {projectedOffsets} from './editor_line_offsets.mjs';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide the local npm archive directory');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'cm-php-html-indent.'));
const path = process.env.PATH;
try {
    // Only extraction tools are available. Missing archives cannot fall back to curl.
    for (const tool of ['tar', 'gzip']) symlinkSync(`/usr/bin/${tool}`, join(scratch, tool));
    process.env.PATH = scratch;
    const {load, pins, installed} = pinnedModules(archives, scratch);
    const {php} = await load('@codemirror/lang-php');
    const {EditorState} = await load('@codemirror/state');
    const {getIndentation, IndentContext, indentUnit} = await load('@codemirror/language');
    console.log(JSON.stringify({packages: [...installed.keys()].sort().map(name => {
        const {version, integrity} = pins.get(name);
        return {name, version, integrity};
    })}));

    const create = (doc, hasHtml) => EditorState.create({doc, extensions: [
        php(hasHtml ? {} : {baseLanguage: null}), EditorState.tabSize.of(4), indentUnit.of('   '),
    ]});
    const observe = (state, source, lines) => {
        const {byteAt} = projectedOffsets(source);
        return lines.flatMap(number => {
            const {from} = state.doc.line(number);
            const simulateBreak = from;
            return [undefined, {simulateBreak}, {simulateBreak, simulateDoubleBreak: true}, {
                overrideIndentation: start => start === state.doc.line(number - 1).from ? 6 : -1,
            }].map((options, mode) => [byteAt(from), mode,
                options ? getIndentation(new IndentContext(state, options), from)
                    : getIndentation(state, from)]);
        });
    };
    for (const [name, source, lines, editPrefix, insert, hasHtml = true] of [
        ['open tag after inline PHP', '<main><?= $a ?><div\nclass="x">\ncontent\n</div>\n</main>', [2, 3, 4], '<main><?= $a', ' . $b'],
        ['quoted Unicode and a leading tab', '\t<?php echo "🦀"; ?><p\r\nclass="x"\r\n>ok</p>', [2, 3], '\t<?php echo "🦀', 'é'],
        ['multiline PHP before open tag', '  <?php echo $a;\n  ?> <x\n class="x">\ntext\n</x>', [3, 4, 5]],
        ['open tag without PHP', '\t<div\nclass="x">\ncontent\n</div>', [2, 3, 4]],
        ['HTML overlay disabled', '<main><?= $a ?><div\nclass="x">\ncontent\n</div>\n</main>', [2, 3, 4], undefined, undefined, false],
        ['PHP indentation without an HTML overlay', '<?php\nif ($a) {\n    echo "é";\n}\n', [3, 4]],
        ['continued HTML closing tag', '<main>\r\n<?= $a ?></main\r\n >', [3]],
    ]) {
        const state = create(source, hasHtml);
        const before = observe(state, source, lines);
        const row = {name, source, hasHtml, before};
        if (editPrefix !== undefined) {
            assert(source.startsWith(editPrefix));
            const from = projectedOffsets(editPrefix).units;
            const edited = state.update({changes: {from, insert}}).state;
            const next = editPrefix + insert + source.slice(editPrefix.length);
            const after = observe(edited, next, lines);
            assert.deepEqual(after, observe(create(next, hasHtml), next, lines));
            const repaired = edited.update({changes: {from, to: from + insert.length}}).state;
            assert.deepEqual(observe(repaired, source, lines), before);
            row.edit = {at: Buffer.byteLength(editPrefix), insert, after};
        }
        console.log(JSON.stringify(row));
    }
} finally {
    process.env.PATH = path;
    rmSync(scratch, {recursive: true, force: true});
}
