// node lr_range_session.mjs <local archive root> > lr_range_session.tsv
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import {pinnedModules} from '../../../parity-tests/tests/fixtures/pinned_modules.mjs';

const scratch = mkdtempSync(join(tmpdir(), 'lr-range-session-'));
try {
    const {load} = pinnedModules(resolve(process.argv[2]), scratch, {offline: true});
    const {parser} = await load('@lezer/javascript');
    for (const [dialect, parts] of [
        ['', ['let na', 'me = "\ud800', 'x"; ', 'name++;']],
        ['ts', ['let v', ': num', 'ber = 3;']],
        ['jsx', ['let v = <', 'span a="x">', 'é</span>;']],
        ['ts jsx', ['const a: T', ' = <X', '/>;']],
        ['', ['let x', ' = ', ';']],
        ['', ['let x = 1; let y = 2; let z = 3;']],
    ]) {
        let text = '!!!', ranges = [];
        for (let part of parts) {
            ranges.push({from: text.length, to: text.length + part.length});
            text += part + '?#';
        }
        const origin = ranges[0].from;
        const end = ranges.at(-1).to - origin;
        for (let strict of [false, true]) for (let stop of new Set([parts[0].length, end])) {
            const job = parser.configure({dialect, strict}).startParse(text, [], ranges);
            if (stop < end) job.stopAt(origin + stop);
            let output;
            try {
                let tree;
                while (!(tree = job.advance())) {}
                let rows = [], depth = 0;
                tree.iterate({enter(n) { rows.push([depth++, n.type.id, n.from, n.to].join(':')); }, leave() { depth--; }});
                output = rows.join(',');
            } catch (e) {
                const m = /^No parse at (\d+)$/.exec(e.message);
                if (!m) throw e;
                output = 'error:' + (Number(m[1]) - origin);
            }
            console.log([dialect || 'js', Number(strict), Array.from({length:text.length}, (_,i) => text.charCodeAt(i).toString(16)).join(','),
                ranges.map(r => `${r.from}:${r.to}`).join(','), stop, output].join('\t'));
        }
    }
} finally { rmSync(scratch, {recursive:true, force:true}); }
