// node markdown_unit_json_fence.mjs <offline-archive-root> > markdown_unit_json_fence.jsonl
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'markdown-unit-json-fence-'));
try {
    const {pins, installed, load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {Compartment, EditorState, Text, Transaction} = await load('@codemirror/state');
    const {cursorSyntaxLeft, cursorSyntaxRight, insertNewlineAndIndent, selectSyntaxLeft, selectSyntaxRight, selectParentSyntax} = await load('@codemirror/commands');
    const {closeBrackets, insertBracket} = await load('@codemirror/autocomplete');
    const {Direction} = await load('@codemirror/view');
    const {IndentContext, foldable, getIndentation, matchBrackets, syntaxTree} = await load('@codemirror/language');
    const {highlightTree, tags} = await load('@lezer/highlight');
    const tagNames = new Map(Object.entries(tags).map(([name, tag]) => [tag, name]));
    const {commonmarkLanguage, markdown} = await load('@codemirror/lang-markdown');
    const {jsonLanguage} = await load('@codemirror/lang-json');
    const {IterMode, NodeProp} = await load('@lezer/common');
    const packages = [...installed.keys()].sort().map(key => {
        const {name, version, integrity, commit} = pins.get(key);
        return {name, version, integrity, commit};
    });
    const emit = row => console.log(JSON.stringify(row));
    emit({packages});

    const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
    const range = ({from, to}) => [from, to];
    const marker = new NodeProp();
    const configured = jsonLanguage.configure({props: [marker.add({JsonText: 'configured'})]});
    const install = (word, language = configured) => markdown({codeLanguages(info) {
        assert(!/\s/u.test(info), `expected the first word, got ${info}`);
        return info === word ? language : null;
    }});
    const data = jsonLanguage.data.of({fenceProbe: 'json'});
    const mountRows = state => {
        const result = [];
        syntaxTree(state).iterate({mode: IterMode.IgnoreMounts, enter(node) {
            const mount = node.tree?.prop(NodeProp.mounted);
            if (mount?.tree.type.name !== 'JsonText') return;
            const ranges = mount.overlay.map(({from, to}) => [node.from + from, node.from + to]);
            const children = node.node.getChildren('CodeText').map(range);
            assert.deepEqual(ranges, children);
            assert.equal(mount.bracketed, true);
            const origin = ranges[0][0];
            const nodes = [];
            let depth = 0;
            mount.tree.iterate({
                enter({name, from, to}) { nodes.push([depth++, name, origin + from, origin + to]); },
                leave() { depth--; },
            });
            result.push({host: range(node), ranges, nodes, marker: mount.tree.type.prop(marker) ?? null});
        }});
        return result;
    };
    const capture = (name, state) => {
        const overlays = mountRows(state);
        const regions = jsonLanguage.findRegions(state).map(range);
        assert.deepEqual(regions, overlays.flatMap(o => o.ranges));
        const active = Array.from({length: state.doc.length + 1}, (_, at) =>
            [-1, 1].map(side => {
                const active = jsonLanguage.isActiveAt(state, at, side);
                assert.deepEqual(state.languageDataAt('fenceProbe', at, side), active ? ['json'] : []);
                assert.deepEqual(state.languageDataAt('closeBrackets', at, side),
                    active ? [{brackets: ['[', '{', '"']}] : []);
                return Number(active);
            }).join(''));
        const highlights = [];
        highlightTree(syntaxTree(state), {style: values => values.map(tag => {
            assert(tagNames.has(tag));
            return tagNames.get(tag);
        }).join(' ') || null}, (from, to, style) => {
            if (highlights.at(-1)?.[1] === from && highlights.at(-1)[2] === style) {
                highlights.at(-1)[1] = to;
            } else highlights.push([from, to, style]);
        });
        const folds = Array.from({length: state.doc.lines}, (_, line) => {
            const {from, to} = state.doc.line(line + 1);
            const fold = foldable(state, from, to);
            return fold ? range(fold) : null;
        });
        const brackets = [];
        for (let at = 0; at <= state.doc.length; at++) for (const side of [-1, 1]) {
            const found = matchBrackets(state, at, side);
            if (found) brackets.push([at, side, range(found.start), found.end ? range(found.end) : null, found.matched]);
        }
        const indents = Array.from({length: state.doc.length + 1}, (_, at) => [getIndentation(state, at),
            getIndentation(new IndentContext(state, {simulateBreak: at, simulateDoubleBreak: true}), at)]);
        const positions = [...new Set(regions.flatMap(([from, to]) => [from, Math.floor((from + to) / 2), to]))];
        const selection = positions.map(at => {
            const initial = state.update({selection: {anchor: at}}).state;
            const dispatch = (start, run) => {
                let tr;
                if (!run({state: start, textDirectionAt: () => Direction.LTR, dispatch(value) { tr = value; }})) return null;
                assert(tr.changes.empty);
                return tr;
            };
            const result = tr => {
                if (!tr) return null;
                const next = tr.newSelection.main;
                return {range: [next.anchor, next.head], assoc: next.assoc, undirectional: next.undirectional,
                    event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView};
            };
            const motion = [cursorSyntaxLeft, cursorSyntaxRight, selectSyntaxLeft, selectSyntaxRight]
                .map(run => result(dispatch(initial, run)));
            const parents = [];
            let current = initial;
            for (let i = 0; i < 6; i++) {
                const tr = dispatch(current, selectParentSyntax);
                parents.push(result(tr));
                if (!tr) break;
                current = tr.state;
            }
            return {at, motion, parents};
        });
        const input = [];
        for (const [from, to] of regions) for (let at = from + 1; at < to; at++) {
            const left = state.doc.sliceString(at - 1, at), right = state.doc.sliceString(at, at + 1);
            if (left !== '"' && right !== '"' && !(left === ' ' && right === '}')) continue;
            const current = state.update({selection: {anchor: at}}).state;
            const result = tr => tr ? {lines: tr.newDoc.toJSON().map(units), head: tr.newSelection.main.head} : null;
            const quote = result(insertBracket(current, '"'));
            let newline;
            if (left === ' ' && right === '}') {
                insertNewlineAndIndent({state: current, dispatch(tr) { newline = result(tr); }});
            }
            input.push({at, quote, newline});
        }
        return {name, overlays, regions, active: active.map(pair => parseInt(pair, 2)).join(''),
            highlights, folds, brackets, indents, selection, input};
    };
    for (const [name, lines] of [
        ['quoted', ['# Before 😀', '', '> ```jj opts', '> {', '>   "pair": "😀",', '>   "lone": "\ud800x\udc00",', '>   "n": 1', '> }', '> ```', '', '<b>html</b>', '', '```json', 'false', '```']],
        ['listed stored breaks', ['- ~~~jj\uFEFFopts', '  [true,\r', '  null,\nfalse]', '  ~~~', '', '    [0]']],
        ['empty and blank', ['```jj', '```', '', '```jj', '', '```', '', '```', 'true', '```']],
        ['syntax hides quoted brackets and resolves input', ['```jj', '{', '  "brace": "} 😀",', '  "nested": {   }', '}', '```']],
        ['unclosed EOF', ['> ```jj', '> [0]']],
        ['unclosed with final break', ['```jj', 'false', '']],
    ]) {
        const doc = Text.of(lines);
        const slot = new Compartment();
        const state = EditorState.create({doc, extensions: [slot.of(install('jj')), data, closeBrackets()]});
        const variants = [capture('configured', state)];
        if (name === 'quoted') {
            variants.push(capture('reconfigured', state.update({effects: slot.reconfigure(install('json', jsonLanguage))}).state));
            variants.push(capture('default', state.update({effects: slot.reconfigure(markdown())}).state));
            variants.push(capture('parse-only', state.update({effects: slot.reconfigure(commonmarkLanguage)}).state));
            variants.push(capture('retained', state));
        }
        emit({name, lines: lines.map(units), variants});
    }

    // The pinned strict inner parser throws. The Rust host keeps the outer tree instead.
    const lines = ['```jj', '[,]', '```'];
    const doc = Text.of(lines);
    const state = EditorState.create({doc, extensions: [install('jj'), data, closeBrackets()]});
    const strict = jsonLanguage.configure({strict: true});
    assert.throws(() => install('jj', strict).language.parser.parse(doc.toString()), /No parse at 7/);
    emit({name: 'strict witness', lines: lines.map(units), variants: [capture('configured', state)], strictError: 7});
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
