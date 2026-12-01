import assert from 'node:assert/strict';
import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('a11yOracle');
        await page('Accessibility.enable');
        const transcript = [];
        async function report(phase) {
            const dom = await evaluate('a11yOracle.observe()');
            const {nodes} = await page('Accessibility.getFullAXTree');
            for (const label of ['Editor','Find']) {
                const key = label.toLowerCase();
                const node = nodes.find(node => node.role?.value === 'textbox' && node.name?.value === label);
                if (!dom[label]) {
                    assert.equal(node,undefined,`no ${label} control`);
                    transcript.push(`ax=${phase}/${key} missing`);
                    continue;
                }
                assert.ok(node,`expected ${label} textbox`);
                const property = name => node.properties?.find(p => p.name === name)?.value?.value;
                assert.match(String(property('editable')), /^(richtext|plaintext)$/);
                const {text,selection,placeholder} = dom[label];
                assert.equal(node.value?.value ?? '',text);
                // AT-SPI only exposes placeholders for empty inputs. Compare that subset.
                const hint = text ? '' : placeholder;
                transcript.push(`ax=${phase}/${key} name=${node.name.value} multiline=${Boolean(property('multiline'))} focused=${Boolean(property('focused'))} text=${JSON.stringify(text)} selection=${selection} placeholder=${JSON.stringify(hint)}`);
            }
        }
        async function key(key, code, windowsVirtualKeyCode, modifiers = 0) {
            for (const type of ['keyDown', 'keyUp']) {
                await page('Input.dispatchKeyEvent', {type, key, code, windowsVirtualKeyCode, modifiers});
            }
        }
        await report('initial');
        await evaluate('a11yOracle.select()');
        await report('selected');
        await key('f','KeyF',70,2);
        await report('open');
        await key('Backspace','Backspace',8);
        await report('empty');
        await key('Escape','Escape',27);
        await report('closed');
        await evaluate(`a11yOracle.finish(${JSON.stringify(transcript)})`);
    });
}
