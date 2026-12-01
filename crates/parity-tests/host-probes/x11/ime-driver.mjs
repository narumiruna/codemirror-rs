import {driveBrowser} from './browser-driver.mjs';

export default function drive(chrome, args, url) {
    return driveBrowser(chrome, args, url, async ({page, evaluate, ready}) => {
        await ready('imeOracle');
        await page('Input.imeSetComposition', {text: '´', selectionStart: 1, selectionEnd: 1});
        await evaluate('imeOracle.report("preedit")');
        await page('Input.insertText', {text: 'é'});
        await evaluate('imeOracle.report("commit")');
        for (const type of ['keyDown', 'keyUp']) {
            await page('Input.dispatchKeyEvent', {type, key: 'z', code: 'KeyZ', windowsVirtualKeyCode: 90, modifiers: 2});
        }
        await evaluate('imeOracle.finish()');
    });
}
