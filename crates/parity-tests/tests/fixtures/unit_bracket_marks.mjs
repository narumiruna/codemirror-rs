// node crates/parity-tests/tests/fixtures/unit_bracket_marks.mjs <local-archive-root>
import assert from 'node:assert/strict';
import {appendFileSync, existsSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

assert.equal(process.argv.length, 3, 'provide local npm archives');
const archives = resolve(process.argv[2]);
const scratch = mkdtempSync(join(tmpdir(), 'unit-bracket-marks-'));
const units = s => Array.from({length: s.length}, (_, i) => s.charCodeAt(i));
try {
    const {pins, load, install} = pinnedModules(archives, scratch);
    for (const {name, version} of pins.values()) {
        const path = join(archives, name.replace('/', '__'), `${name.split('/').at(-1)}-${version}.tgz`);
        assert(existsSync(path), `missing offline archive: ${path}`);
    }
    const pkg = '@codemirror/language';
    appendFileSync(install(pkg).url, '\nexport {bracketMatcher};\n');
    const {bracketMatching, bracketMatcher} = await load(pkg);
    const {EditorSelection: S, EditorState, Compartment, Text} = await load('@codemirror/state');
    const {Decoration} = await load('@codemirror/view');
    const {json} = await load('@codemirror/lang-json');
    assert.equal(pins.get(pkg).version, '6.13.1');
    const options = ({afterCursor, brackets, maxScanDistance, custom}) => bracketMatching(Object.fromEntries(
        Object.entries({afterCursor, brackets, maxScanDistance,
            renderMatch: custom ? (match, state) => [Decoration.mark({class: `probe-${state.doc.length}`})
                .range(match.start.from, match.start.to)] : undefined}).filter(([,value]) => value !== undefined)));
    const selection = ranges => S.create(ranges.map(([a, h]) => S.range(a, h)));
    for (const [name, lines, ranges, conf, actions] of [
        ['caret ordering, mismatch and nonempty selection', ['(😀)', '[}', '\ud800{'], [[0,0],[5,5],[9,10]], {}, [
            {ranges:[[1,1],[6,6],[10,10]]}, {ranges:[[0,0]]}, {conf:{afterCursor:false}},
            {ranges:[[0,0]]}, {conf:null}, {conf:{afterCursor:true}},
        ]],
        ['surrogate-interior bracket and custom renderer', ['😀'], [[1,1]], {brackets:'😀', custom:true}, [
            {ranges:[[2,2]]}, {changes:[2,2, '!']}, {conf:null}, {conf:{brackets:'😀'}},
        ]],
        ['layout independent scan respects stored breaks', ['(a\r', '', ')'], [[1,1]], {maxScanDistance:1}, [
            {conf:{maxScanDistance:20}}, {ranges:[[1,1]]},
        ]],
        ['JSON marks skip a closing array bracket in a quoted string', ['["😀]", 1]'], [[1,1]], {json:true}, [
            {ranges:[[4,4]]}, {ranges:[[9,9]]}, {changes:[6,6, '\ud800']}, {ranges:[[1,1]]},
        ]],
    ]) {
        const compartment = new Compartment();
        let configured = conf;
        const view = {composing:false, state:EditorState.create({doc:Text.of(lines), selection:selection(ranges),
            extensions:[EditorState.allowMultipleSelections.of(true), conf.json ? json() : [], compartment.of(options(conf))]})};
        let plugin = bracketMatcher.create(view);
        const steps = [];
        const collect = () => {
            const marks = [];
            if (!plugin) return null;
            for (let iter=plugin.decorations.iter(); iter.value; iter.next()) {
                marks.push([iter.from, iter.to, iter.value.spec.class]);
            }
            return marks;
        };
        steps.push(collect());
        for (const action of actions) {
            const spec = {};
            if ('conf' in action) spec.effects = compartment.reconfigure(action.conf ? options(action.conf) : []);
            if (action.ranges) spec.selection = selection(action.ranges);
            if (action.changes) {
                const [from,to,insert] = action.changes;
                spec.changes = {from,to,insert};
            }
            const tr = view.state.update(spec);
            view.state = tr.state;
            const next = 'conf' in action ? action.conf : configured;
            if (!next) plugin = null;
            else if (!plugin) plugin = bracketMatcher.create(view);
            else plugin.update({state:tr.state, view, docChanged:tr.docChanged, selectionSet:!!tr.selection,
                changes:tr.changes});
            configured = next;
            steps.push(collect());
        }
        const encode = conf => conf && {...conf, brackets:conf.brackets && units(conf.brackets)};
        const encodedActions = actions.map(a => 'conf' in a ? {conf:encode(a.conf)} : a.changes ?
            {changes:[...a.changes.slice(0,2), units(a.changes[2])]} : a);
        console.log(JSON.stringify({name, lines:lines.map(units), ranges, conf:encode(conf), actions:encodedActions, steps}));
    }
} finally {
    rmSync(scratch, {recursive:true, force:true});
}
