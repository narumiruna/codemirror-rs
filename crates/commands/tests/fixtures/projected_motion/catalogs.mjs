// Reproduce the shared commands_bindings.jsonl fixture with the browser harness.
import * as commands from '@codemirror/commands';

const names = new Map(Object.entries(commands).map(([name, value]) => [value, name]));
const rows = [];
for (const catalog of ['standardKeymap', 'defaultKeymap', 'emacsStyleKeymap', 'historyKeymap', 'indentWithTab']) {
    for (const binding of [commands[catalog]].flat()) {
        const row = {catalog};
        for (const [key, value] of Object.entries(binding)) {
            if (typeof value === 'function' && !names.has(value)) throw Error(`Unknown binding in ${catalog}`);
            row[key] = typeof value === 'function' ? names.get(value) : value;
        }
        rows.push(JSON.stringify(row));
    }
}
globalThis.nativeSupport = rows;
