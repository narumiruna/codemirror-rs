// node python_recovery_statements.mjs <pinned archive directory> > python_recovery_statements.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';
import {projectedOffsets} from '../../../parity-tests/tests/fixtures/editor_line_offsets.mjs';

const inputs = [
    "0\n)\n \t\n",
    "0\n); []",
    "0\n42)\n[]",
    "0\nf([1)\n[]",
    "0\nf([]]\n[]",
    "0\nx=[(1]]",
    "0\nf([]]]",
    "0\n)\n[",
    "0\n)\n[]\n?",
    "root = 1\ntry\nfinally:\n    pass\n",
    "root = 1\ntry\n    pass\nfinally:\n    value =\n",
    "root = 1\ntry\n    value =\nfinally:\n    pass\n",
    "root = 1\ntry\n    pass\nfinally:\n    pass\n?\n",
    "before = 1\ndef f():\npass\n?\n",
    "before = 1\ndef f():\npass\na =\n",
    "root = 1\nimport module.\nuse(module)\n",
    "root = 1\ncall(obj.)\nuse(root)\n",
    "root = 1\nx = obj.?\nuse(root)\n",
    "root = 1\nx = obj..\nuse(root)\n",
    "root = 1\nx = obj.\ny = obj.\n",
    "root = 1\ndef run(arg=?, tail=root):\n    return tail\nlast = root\n",
    "root = 1\ndef run(arg=, tail=):\n    return tail\nlast = root\n",
    "root = 1\ndef run(arg=):\n    return arg\nlast = ?\n",
    "root = 1\ndef run(arg: , tail=root):\n    return tail\nlast = root\n",
    "root = 1\nfn = lambda arg=, tail=root: tail\nlast = root\n",
    "items = []\nfor item in items\ntail = items\n",
    "items = []\nfor item in items",
    "items = []\nfor item in items pass\n",
    "items = []\nfor item in items\n    value =\n",
    "items = []\nfor item in items\n    pass\n?\n",
    "items = []\nwhile items\n    pass\n",
    "root = 1\nclass Example(Base)\ntail = root\n",
    "root = 1\nclass Example(Base)\n",
    "root = 1\nclass Example(Base) pass\n",
    "root = 1\nclass Example(Base)\n    field =\n",
    "root = 1\nclass Example(Base)\n    pass\n?\n",
    "root = 1\nclass Example\n    field = root\n    def run(self):\n        return root\ntail = root\n",
    "root = 1\nf(1 + ?, root)\nlater = 2\n",
    "root = 1\nf(1 +, 2 *)\nlater = 2\n",
    "root = 1\nf(1 +, root)\nlater = ?\n",
    "root = 1\nx = (1 +)\nlater = 2\n",
    "root = 1\nf(1 ==, root)\nlater = 2\n",
    "root = 1\nf(key=?, root)\nlater = 2\n",
    "root = 1\nf(key=, rest=)\nlater = 2\n",
    "root = 1\nf(key=, rest=root)\nlater = ?\n",
    "root = 1\nf(key :=)\nlater = 2\n",
    "root = 1\nx = (key=)\nlater = 2\n",
    "root = 1\ndef run(arg)\nnext = root\n",
    "root = 1\ndef run(arg)\n",
    "root = 1\ndef run(arg) return arg\n",
    "root = 1\ndef run(arg)\n    return arg\n?\n",
    "root = 1\ndef run(arg)\n    result =\n",
    "root = 1\nif root\n    use(root)\n",
    "if ready:\n    pass\nelse\ntail = 0\n",
    "if ready:\n    pass\nelse\n    value =\n",
    "if ready:\n    pass\nelse\n    pass\n?\n",
    "if ready:\n    pass\nelif other\n    pass\n",
    "seed = 2\nif ready\n    pass\n",
    "root = 1\nbroken +=\nlater = 2\n",
    "root = 1\nbroken = 1 +\nlater = 2\n",
    "root = 1\nbroken = ?\nlater = 2\n",
    "root = 1\nbroken =\nlater = 2\n?\n",
    "root = 1\nbroken =\nother =\nlater = 2\n",
    "items = [1]\nx = items[1 +]\nafter = items\n",
    "items = [1]\nx = items[?]\nafter = items\n",
    "items = [1]\nx = items[]\ny = items[]\n",
    "items = [1]\nx = items[]\ny = ?\n",
    "# 😀\r\nif a\r\n    f([x)]\r\nelif b\r\n    print(a)\r\nz = 4\r\n"
];
const scratch = mkdtempSync(join(tmpdir(), 'python-recovery-statements-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {EditorState} = await load('@codemirror/state');
    const {python} = await load('@codemirror/lang-python');
    const {syntaxTree, foldable, getIndentation, indentUnit} = await load('@codemirror/language');
    const extensions = [python(), indentUnit.of('    ')];
    for (const source of inputs) {
        const {byteAt} = projectedOffsets(source);
        const first = source.indexOf('\n') + 1;
        const start = EditorState.create({doc: source.slice(0, first), extensions});
        const edited = start.update({changes: {from: start.doc.length, insert: source.slice(first)}}).state;
        function snapshot(state) {
            let depth = 0;
            const nodes = [], lines = [];
            syntaxTree(state).iterate({enter(n) {nodes.push([depth++, n.name, byteAt(n.from), byteAt(n.to)]);}, leave() {depth--;}});
            for (let i = 1; i <= state.doc.lines; i++) {
                const {from, to} = state.doc.line(i), fold = foldable(state, from, to);
                lines.push([byteAt(from), byteAt(to), getIndentation(state, from), fold && [byteAt(fold.from), byteAt(fold.to)]]);
            }
            return {nodes, lines};
        }
        const after = snapshot(edited);
        assert.deepEqual(after, snapshot(EditorState.create({doc: source, extensions})));
        console.log(JSON.stringify({source, before: snapshot(start), after}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
