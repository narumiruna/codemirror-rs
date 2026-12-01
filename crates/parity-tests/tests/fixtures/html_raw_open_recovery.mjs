// node crates/parity-tests/tests/fixtures/html_raw_open_recovery.mjs <pinned-archive-directory>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = realpathSync(mkdtempSync(join(tmpdir(), 'html-raw-open-recovery-')));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {html} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage, typescriptLanguage, jsxLanguage, tsxLanguage} =
        await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, NodeProp, TreeFragment} = await load('@lezer/common');
    const {EditorState} = await load('@codemirror/state');
    const parsers = new Map([
        [cssLanguage.parser, 'css'], [javascriptLanguage.parser, 'js'],
        [typescriptLanguage.parser, 'ts'], [jsxLanguage.parser, 'jsx'],
        [tsxLanguage.parser, 'tsx'], [jsonLanguage.parser, 'custom-json'],
    ]);
    const nestedLanguages = [
        {tag: 'textarea', attrs: attrs => attrs.mode === '😀&amp;', parser: jsonLanguage.parser},
        {tag: 'script', attrs: attrs => attrs.mode === 'override', parser: jsonLanguage.parser},
    ];

    function bytePositions(source) {
        const byte = [0];
        let units = 0, bytes = 0;
        for (const ch of source) {
            units += ch.length;
            bytes += Buffer.byteLength(ch);
            byte[units] = bytes;
        }
        return byte;
    }

    function snapshot(tree, source) {
        const byte = bytePositions(source);
        const offset = at => {
            assert.ok(Number.isInteger(byte[at]), `split scalar at ${at} in ${JSON.stringify(source)}`);
            return byte[at];
        };
        const rows = [], mounts = [];
        const cursor = tree.cursor(IterMode.IgnoreMounts);
        function visit(depth) {
            rows.push([depth, cursor.name, offset(cursor.from), offset(cursor.to)]);
            const mount = cursor.tree?.prop(NodeProp.mounted);
            if (mount) {
                assert.equal(mount.overlay, null);
                assert.equal(mount.bracketed, true);
                assert.equal(mount.tree.length, cursor.to - cursor.from);
                const kind = parsers.get(mount.parser)
                    ?? (mount.tree.type.name === 'SingleExpression' ? 'json-expr' : null);
                assert.ok(kind, mount.tree.type.name);
                mounts.push([kind, offset(cursor.from), offset(cursor.to)]);
            }
            if (cursor.firstChild()) {
                do visit(depth + 1); while (cursor.nextSibling());
                cursor.parent();
            }
        }
        visit(0);
        return {rows, mounts};
    }

    function comments(state, source) {
        assert.equal(state.doc.toString(), source);
        return Object.entries(bytePositions(source))
            .filter(([at]) => !(source[Number(at) - 1] === '\r' && source[Number(at)] === '\n'))
            .map(([at, byte]) => [byte, ...[-1, 1].map(side => state.languageDataAt('commentTokens', Number(at), side)
                .map(tokens => tokens.line ?? tokens.block.open))]);
    }

    const editorCases = new Set([
        'empty script', 'empty CSS after CRLF', 'unrouted type', 'child starts at markup',
        'style body before exact close', 'unterminated lang with CRLF',
    ]);
    for (const [name, left, removed, right, custom = false] of [
        ['empty script', '<script', '>', ''],
        ['empty CSS after CRLF', 'é😀\r\n<STYLE lang=css\r\n\t', '>', ''],
        ['empty TS in parent', '<main><script type="text/typescript"', '>', ''],
        ['JSX type', '<script type=text/jsx\n', '>', ''],
        ['TSX type', '<script type=text/typescript-jsx\r', '>', ''],
        ['JSON expression', '<script type="application/ld+json"', '>', ''],
        ['unrouted type', '<script type="unknown"', '>', ''],
        ['last duplicate type wins', '<script type=unknown type=module ', '>', ''],
        ['textarea has no stock parser', '<textarea\r\n ', '>', ''],
        ['custom textarea body', '<textarea mode="😀&amp;" ', '>', '<x>é\r\n</textarea>', true],
        ['custom unfinished predicate', '<textarea mode="😀&amp;\r', '">', '', true],
        ['custom override', '<script mode=override type=unknown\r\n', '>', '', true],
        ['child starts at markup', '🍵<script \r\n', '>', '<b>é</b></script><p>尾</p>'],
        ['raw body extends to EOF', '<script ', '>', '<b>é\r\n'],
        ['empty body before raw close', '<style ', '>', '</style><p>尾</p>'],
        ['style body before exact close', '<style\t', '>', '<x>é\r\n</STYLE> <y></style>'],
        ['textarea body before exact close', '<textarea ', '>', '<b>😀\r</b></textarea>'],
        ['stray slash belongs to body', '<script ', '>', '/ x>y\n</script>'],
        ['trailing whitespace after missing value', '<script lang=\r\n ', 'ts>', ''],
        ['unterminated type with LF', '<script type="text/typescript\n', '">', ''],
        ['unterminated lang with lone CR', '<style lang="css\r', '">', ''],
        ['unterminated lang with CRLF', '<style lang="css\r\n', '">', ''],
        ['unterminated type with supplementary scalar', '<script type="text/typescript😀', '">', ''],
        ['unterminated title with reference', '<script title=\'é😀&amp;\r\n', "'>", ''],
        ['self-close dialect control', '<script', '/>', ''],
        ['foreign self-close control', '<svg><script', '/>', ''],
        ['raw lookalike inside comment', '<!-- <script', '>', ' 🍵\r\n -->'],
    ]) {
        for (const [matchClosingTags, selfClosingTags] of [[true, false], [false, false], [true, true], [false, true]]) {
            const support = html({matchClosingTags, selfClosingTags, nestedLanguages: custom ? nestedLanguages : []});
            const parser = support.language.parser;
            const source = left + removed + right, broken = left + right;
            const at = left.length, end = at + removed.length;
            const start = parser.parse(source);
            const fragments = (tree, toA, toB) => TreeFragment.applyChanges(
                TreeFragment.addTree(tree), [{fromA: at, toA, fromB: at, toB}]);
            const changed = parser.parse(broken, fragments(start, end, at));
            const repaired = parser.parse(source, fragments(changed, at, end));
            const initial = snapshot(start, source), recovered = snapshot(changed, broken);
            assert.deepEqual(recovered, snapshot(parser.parse(broken), broken), name);
            assert.deepEqual(initial, snapshot(repaired, source), name);
            const record = {name, matchClosingTags, selfClosingTags, custom, source, broken, removed,
                at: Buffer.byteLength(left), initial, recovered};
            if (matchClosingTags && !selfClosingTags && editorCases.has(name)) {
                // Split on LF only so the state's parser also sees the original CR bytes.
                const state = EditorState.create({doc: source, extensions: [EditorState.lineSeparator.of('\n'), support]});
                const changed = state.update({changes: {from: at, to: end}}).state;
                const repaired = changed.update({changes: {from: at, insert: removed}}).state;
                record.comments = {initial: comments(state, source), recovered: comments(changed, broken)};
                assert.deepEqual(comments(repaired, source), record.comments.initial, name);
            }
            console.log(JSON.stringify(record));
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
