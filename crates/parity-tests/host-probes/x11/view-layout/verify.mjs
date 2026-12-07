// Compare independently measured frames, including unrounded horizontal character edges.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const lines = path => readFileSync(path,'utf8').trimEnd().split(/\r?\n/);
const [browser,native] = process.argv.slice(2).map(lines);
assert.equal(browser.find(l=>l.startsWith('cells ')).split(' ').length,19);
assert.deepEqual(native,browser,'layout, input, and compositor samples');
