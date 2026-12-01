// node crates/parity-tests/tests/fixtures/html_raw_attribute_recovery.mjs <pinned-archive-directory>
import assert from 'node:assert/strict';
import {mkdtempSync, realpathSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const scratch = realpathSync(mkdtempSync(join(tmpdir(), 'html-raw-attribute-recovery-')));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch);
    const {parser: plain} = await load('@lezer/html');
    const {html} = await load('@codemirror/lang-html');
    const {cssLanguage} = await load('@codemirror/lang-css');
    const {javascriptLanguage, typescriptLanguage} = await load('@codemirror/lang-javascript');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, NodeProp, TreeFragment} = await load('@lezer/common');
    const parsers = new Map([[cssLanguage.parser, 'css'], [javascriptLanguage.parser, 'js'],
        [typescriptLanguage.parser, 'ts'], [jsonLanguage.parser, 'custom-json']]);
    const nestedLanguages = [
        {tag: 'textarea', attrs: attrs => attrs.mode === '😀', parser: jsonLanguage.parser},
    ];
    const nestedAttributes = [
        {name: 'mode', tagName: 'textarea', parser: jsonLanguage.parser},
    ];

    function snapshot(tree, source) {
        const bytes = [0];
        let unit = 0, byte = 0;
        for (const ch of source) {
            unit += ch.length;
            byte += Buffer.byteLength(ch);
            bytes[unit] = byte;
        }
        function offset(at) {
            assert.ok(Number.isInteger(bytes[at]), `split scalar at ${at} in ${JSON.stringify(source)}`);
            return bytes[at];
        }
        const rows = [], mounts = [];
        let depth = 0;
        tree.iterate({mode: IterMode.IgnoreMounts, enter(node) {
            rows.push([depth++, node.name, offset(node.from), offset(node.to)]);
            const mount = node.tree?.prop(NodeProp.mounted);
            if (!mount) return;
            const kind = parsers.get(mount.parser);
            assert.ok(kind, mount.tree.type.name);
            const ranges = mount.overlay ?? [{from: 0, to: node.to - node.from}];
            assert.equal(ranges.length, 1);
            const [{from, to}] = ranges;
            assert.equal(mount.tree.length, to - from);
            mounts.push([kind, offset(node.from + from), offset(node.from + to)]);
        }, leave() { depth--; }});
        return {rows, mounts};
    }

    for (const matchClosingTags of [true, false]) {
        for (const selfClosingTags of [false, true]) {
            const parser = html({matchClosingTags, selfClosingTags, nestedLanguages, nestedAttributes}).language.parser;
            const dialect = [!matchClosingTags && 'noMatch', selfClosingTags && 'selfClosing'].filter(Boolean).join(' ');
            const lezer = plain.configure({dialect});
            for (const [name, left, insert, right] of [
                ['unknown script type at EOF', '<script type=', '<', 'p>'],
                ['TypeScript and later HTML', '<main>é🍵\r\n<script type=\r\n', '<', 'text/typescript\t>let n: string = "😀";\r\n</script><i>尾</i></main>'],
                ['CSS with whitespace after error', '<STYLE lang=', '<', '\r\ncss>p { color: red; }\r\n</style>'],
                ['custom value and custom body', '<textarea mode=', '<', '😀>{"name":"尾"}\r\n</textarea><p mode=😀>later</p>'],
                ['self-close dialect', '<script lang=', '<', 'ts />'],
                ['unquoted slash is not a delimiter', '<script lang=', '<', 'ts/>'],
                ['no value', '<script type=', '<', '>x</script>'],
                ['no end delimiter', '<script type=', '<', 'p'],
                ['double less-than', '<script type=', '<<', 'p>'],
            ]) {
                const source = left + right, broken = left + insert + right;
                const at = left.length, end = at + insert.length;
                const start = parser.parse(source);
                const fragments = (tree, toA, toB) => TreeFragment.applyChanges(
                    TreeFragment.addTree(tree), [{fromA: at, toA, fromB: at, toB}]);
                const changed = parser.parse(broken, fragments(start, at, end));
                const repaired = parser.parse(source, fragments(changed, end, at));
                const initial = snapshot(start, source), recovered = snapshot(changed, broken);
                assert.deepEqual(recovered, snapshot(parser.parse(broken), broken), name);
                assert.deepEqual(initial, snapshot(repaired, source), name);
                assert.deepEqual(initial.rows, snapshot(lezer.parse(source), source).rows, name);
                assert.deepEqual(recovered.rows, snapshot(lezer.parse(broken), broken).rows, name);
                console.log(JSON.stringify({name, matchClosingTags, selfClosingTags, source, broken,
                    at: Buffer.byteLength(left), insert, initial, recovered}));
            }
        }
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
