// Regenerate: node crates/parity-tests/tests/fixtures/utf16_visual_group.mjs <archive-root>
import assert from 'node:assert/strict';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from './pinned_modules.mjs';

const H = '\ud83d', L = '\ude00';
const motion = ['cursorGroupForward', 'cursorGroupBackward', 'selectGroupForward', 'selectGroupBackward',
    'cursorGroupForwardWin', 'selectGroupForwardWin'];
const all = [...motion, 'deleteGroupForwardWin',
    'cursorCharForward', 'cursorCharBackward', 'selectCharForward', 'selectCharBackward',
    'cursorSubwordForward', 'cursorSubwordBackward', 'selectSubwordForward', 'selectSubwordBackward'];
const cases = [
    {name: 'forward in an odd run moves backward in document order', lines: ['a אבג-ד e'],
        ranges: [[6, 6, 1, 1, 11.5]]},
    {name: 'association before the same bidi boundary', lines: ['ab אבג cd'], ranges: [[3, 3, -1, null, 5.25]]},
    {name: 'association after the same bidi boundary', lines: ['ab אבג cd'], ranges: [[3, 3, 1, null, 5.25]]},
    {name: 'RTL base with a level-two run and a later caret', lines: ['אבג one  two! ד'], rtl: true,
        ranges: [[6, 6, -1, 2], [12, 12, 1, 1]], main: 1},
    {name: 'surrogate interiors on either side of combining marks', lines: ['A😀\u0300B x A😀Z'],
        ranges: [[2, 2], [10, 10]], main: 1},
    {name: 'word extras match exact lone units and shared halves', lines: ['a😀' + H + 'b🈀' + L + 'c d-e'],
        ranges: [[0, 0], [2, 2], [6, 6], [10, 10]], main: 2, wordBefore: [8, H + '-']},
    {name: 'word classification uses Alphabetic, Number, and ECMAScript whitespace',
        lines: ['!\u0345Ⅷ²_𐐀文\u0085\u200b\ufeff\u00a0\tZ'],
        ranges: [[0, 0], [8, 8], [10, 10]], main: 1, wordBefore: [13, '\ufeff\t']},
    {name: 'a word rule is resolved at the moving head, including a swapped head', lines: ['a-a b-b c-c'],
        ranges: [[5, 7, 0, null, null, true], [10, 10]], wordBefore: [7, '-']},
    {name: 'stored breaks, empty rows, and literal CRLF and LF clusters', lines: ['a\r\n\u0300b', '', '\n\u0300\t c'],
        separator: '<>', ranges: [[1, 1], [6, 6], [8, 8]], main: 1},
    {name: 'forward skip revisits an earlier set and lands inside a surrogate pair',
        lines: ['ab cd ef😀x'], ranges: [[0, 0], [11, 11, 1, 2, 7.25]], main: 1,
        atoms: [[[4, 9]], [[1, 6]]]},
    {name: 'motion retries within one set; selected endpoints only visit it once', lines: ['ab cd ef gh'],
        ranges: [[0, 0], [7, 3]], atoms: [[[1, 6], [4, 9]]]},
    {name: 'visual forward takes backward atomic bias', lines: ['a אבג-ד e'], ranges: [[6, 6, 1, 1]],
        atoms: [[[2, 4]], [[3, 6]]]},
    {name: 'strict interiors skip; shared edges and zero-width atoms do not', lines: ['ab cd ef'],
        ranges: [[0, 0], [8, 8, 1, 2, 7.25]], main: 1, atoms: [[[0, 2], [2, 2], [2, 3], [3, 8]]]},
    {name: 'reversed selection expands endpoints once and announces exact units', lines: ['left middle right'],
        ranges: [[15, 2, -1, 2, 9.5]], atoms: [[[4, 7]], [[0, 4], [12, 16]], [[15, 17]]], phrase: 'Removed ' + L},
    {name: 'ordered endpoint expansion must not revisit earlier sets', lines: ['ab cd ef gh'],
        ranges: [[3, 1]], atoms: [[[4, 9]], [[1, 6]]], phrase: H},
    {name: 'compose backwards and forwards deletes with a reversed selection', lines: ['a אבג-ד e two'],
        ranges: [[6, 6, 1, 1], [9, 7], [10, 10], [13, 13, 1, 2, 4.5]], main: 3},
    {name: 'read-only deletion does not walk but motion still works', lines: ['one [two] three'],
        ranges: [[0, 0], [8, 6]], atoms: [[[4, 9]]], readOnly: true},
    {name: 'read-only nonempty ranges neither expand nor announce', lines: ['one two'], ranges: [[6, 2]],
        atoms: [[[0, 4]]], readOnly: true},
    {name: 'empty document preserves metadata without asking for a word rule', lines: [''],
        ranges: [[0, 0, 1, 2, 9.5]]},
    {name: 'no-step extension returns the original directional range', lines: ['abc'],
        ranges: [[0, 3, 1, 2, 7.25]]},
    {name: 'no-step extension probes the lower endpoint of its original range', lines: ['ab cd ef'],
        ranges: [[3, 8, 1, 2, 7.25]], atoms: [[[1, 5]]]},
    {name: 'undirectional edge reversal and moved range normalization', lines: ['ab cd'],
        ranges: [[0, 1], [2, 5, 0, null, null, true]], main: 1},
    {name: 'acronyms, CamelCase and word punctuation', lines: ['getHTTPServer two_words ABc-Def'],
        ranges: [[0, 0], [3, 3], [13, 13], [17, 17], [26, 26], [28, 28]], main: 4, wordBefore: [30, '-']},
    {name: 'dictionary boundaries, astral suppression, and reversed selection', lines: ['你好世界 你好世界 𐐀你好世界 你好世界'],
        ranges: [[0, 0], [9, 9], [10, 10], [21, 18]], main: 3},
    {name: 'dictionary target is chosen after atomic skipping', lines: ['你好世界 ABC'],
        ranges: [[0, 0], [6, 6]], atoms: [[[3, 6]]]},
    {name: 'nonlinear visual subword does not use its dictionary', lines: ['a مرحبا 你好世界'], rtl: true,
        ranges: [[4, 4, -1], [7, 7, -1], [12, 12, -1]]},
];

assert.equal(process.argv.length, 3, 'expected a directory of SHA-512-pinned npm archives');
const scratch = mkdtempSync(join(tmpdir(), 'utf16-visual-group.'));
try {
    const {pins, install, load} = pinnedModules(resolve(process.argv[2]), scratch);
    assert.equal(pins.get('@codemirror/commands').version, '6.11.2');
    assert.equal(pins.get('@codemirror/view').version, '6.44.0');
    const {EditorSelection, EditorState, RangeSet, RangeValue, Text, Transaction} = await load('@codemirror/state');
    const atom = new class extends RangeValue { endSide = -1; };
    const {url} = install('@codemirror/view');
    // Observe the verified copy before loading it. Do not replace bidi, word,
    // motion, or atomic logic. Standard groups use View's private predicate;
    // Windows commands supply theirs to View. Both take this same raw walk.
    let source = readFileSync(url, 'utf8');
    for (const [anchor, trace] of [
        ['function moveByChar(view, start, forward, by) {', 'by = view.traceGroupWalk(start, forward, by);'],
        ['if (!check) {\n            if (!by)', ''],
        ['function skipAtoms(view, oldPos, pos) {', 'view.traceRawTarget(pos);'],
    ]) {
        assert.equal(source.split(anchor).length, 2, anchor);
        if (trace) source = source.replace(anchor, `${anchor}\n    ${trace}`);
        else source = source.replace(anchor, `if (!by) view.traceSingleChar(char);\n        ${anchor}`);
    }
    writeFileSync(url, source);
    const commandsFile = install('@codemirror/commands').url;
    const commandsSource = readFileSync(commandsFile, 'utf8');
    const segment = 'let segments = Array.from(segmenter.segment(skipped));';
    assert.equal(commandsSource.split(segment).length, 2);
    writeFileSync(commandsFile, commandsSource.replace(segment, `${segment}\n            view.traceDictionary(skipped, forward, segments);`));
    const {Direction, EditorView} = await load('@codemirror/view');
    const commands = await load('@codemirror/commands');
    const units = str => Array.from({length: str.length}, (_, i) => str.charCodeAt(i));
    const showRange = r => [r.anchor, r.head, r.assoc, r.bidiLevel, r.goalColumn ?? null, r.undirectional];
    const show = sel => ({main: sel.mainIndex, ranges: sel.ranges.map(showRange)});
    for (const {name, lines, ranges, main = 0, rtl = false, separator, wordBefore, atoms = [], phrase,
        readOnly = false} of cases) {
        const selection = EditorSelection.create(ranges.map(([a, h, assoc, bidi, goal, undirectional]) => undirectional
            ? EditorSelection.undirectionalRange(a, h) : EditorSelection.range(a, h, goal, bidi, assoc)), main);
        let wordQueries;
        const extensions = [EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(readOnly),
            EditorState.languageData.of((_state, pos, side) => {
                wordQueries.push([pos, side]);
                return wordBefore && pos < wordBefore[0] ? [{wordChars: wordBefore[1]}] : [];
            }),
            ...atoms.map(group => {
                const set = RangeSet.of(group.map(([from, to]) => atom.range(from, to)));
                return EditorView.atomicRanges.of(() => set);
            })];
        if (separator !== undefined) extensions.push(EditorState.lineSeparator.of(separator));
        if (phrase !== undefined) extensions.push(EditorState.phrases.of({'Selection deleted': phrase}));
        const doc = Text.of(lines);
        const state = EditorState.create({doc, selection, extensions});
        const steps = all.map(command => {
            wordQueries = [];
            const calls = [], dictionary = [];
            let tr;
            // Keep the real prototype: Commands tests instanceof EditorView
            // before expanding deletion endpoints. Only the base direction is supplied.
            const view = Object.assign(Object.create(EditorView.prototype), {
                viewState: {state}, bidiCache: [], textDirectionAt: () => rtl ? Direction.RTL : Direction.LTR,
                traceGroupWalk(start, forward, by) {
                    const call = {start: showRange(start), forward, clusters: []};
                    calls.push(call);
                    if (!by) return undefined;
                    return first => {
                        call.clusters.push([units(first), true]); // View always takes its first cluster.
                        const accept = by(first);
                        return next => {
                            const accepted = accept(next);
                            call.clusters.push([units(next), accepted]);
                            return accepted;
                        };
                    };
                },
                traceSingleChar(cluster) {
                    calls.at(-1).clusters.push([units(cluster), true]);
                },
                traceDictionary(text, forward, segments) {
                    const boundary = segments.length <= 1 ? null : (forward ? segments[1] : segments.at(-1)).index;
                    dictionary.push({text: units(text), forward, boundary});
                },
                traceRawTarget(target) {
                    const call = calls.at(-1);
                    assert.equal(call.target, undefined, name);
                    call.target = showRange(target);
                },
                dispatch(transaction) {
                    assert.equal(tr, undefined, name);
                    tr = transaction;
                },
            });
            const handled = commands[command](view);
            assert.equal(handled, tr !== undefined, name);
            assert.ok(calls.every(call => call.target), name);
            if (tr) assert.equal(tr.selection, tr.newSelection, name);
            if (tr && command !== 'deleteGroupForwardWin') assert.equal(tr.state.doc, doc, name);
            return {command, calls, dictionary, wordQueries, dispatch: tr ? {
                changes: tr.changes.toJSON(), selection: show(tr.state.selection), lines: tr.state.doc.toJSON().map(units),
                event: tr.annotation(Transaction.userEvent), scroll: tr.scrollIntoView,
                announce: tr.effects.map(effect => {
                    assert.ok(effect.is(EditorView.announce), `${name}: unexpected effect`);
                    return units(effect.value);
                }),
            } : null};
        });
        console.log(JSON.stringify({name, lines: lines.map(units), initial: show(state.selection), readOnly, rtl, atoms,
            separator: separator && units(separator), phrase: phrase && units(phrase),
            wordBefore: wordBefore && [wordBefore[0], units(wordBefore[1])], steps}));
    }
} finally {
    rmSync(scratch, {recursive: true, force: true});
}
