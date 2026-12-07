import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from '../browser-driver.mjs';

export default (chrome,args,url) => driveBrowser(chrome,args,url,async ({page,evaluate,ready}) => {
    assert.equal((await page('Browser.getVersion')).product, 'Chrome/159.0.8154.6');
    await ready('setupScene');
    async function sample(label) {
        await evaluate('new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))');
        const coords = await evaluate(`setupScene.sample(${JSON.stringify(label)})`);
        const {data} = await page('Page.captureScreenshot',{format:'png'});
        await evaluate(`(async () => {
            const img = new Image(); img.src='data:image/png;base64,${data}'; await img.decode();
            const c=document.createElement('canvas'); c.width=img.width; c.height=img.height;
            const ctx=c.getContext('2d'); ctx.drawImage(img,0,0);
            setupScene.pixels(${JSON.stringify(coords)}.map(([x,y])=> Array.from(ctx.getImageData(x,y,1,1).data.slice(0,3), n=>n.toString(16).padStart(2,'0')).join('')));
        })()`);
    }
    const key = async (key,code,windowsVirtualKeyCode,modifiers=0,text) => {
        const params={key,code,windowsVirtualKeyCode,modifiers};
        await page('Input.dispatchKeyEvent',{type:'keyDown',...params,text});
        await page('Input.dispatchKeyEvent',{type:'keyUp',...params});
    };
    const config = mode => evaluate(`setupScene.configure('${mode}')`);
    const settle = () => delay(260); // typing delay, DOM publication, and interaction delay
    async function click(target) {
        const [x,y] = await evaluate(`setupScene.${target}()`);
        for (const type of ['mousePressed','mouseReleased']) await page('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
    }
    if (url.endsWith('#go') || url.endsWith('#go-mounted')) {
        await click('goPrefix');
        await key('z','KeyZ',90,0,'z'); await settle(); await sample('go-typed');
        await key('ArrowDown','ArrowDown',40); await sample('go-down');
        await key('Enter','Enter',13); await settle(); await sample('go-pick');
        await evaluate('setupScene.done()');
        return;
    }
    await sample('initial');
    await click('click');
    await sample('pointer');
    await key('a','KeyA',65,0,'a'); await settle(); await sample('minimal-type');
    await key(' ','Space',32,2); await settle(); await sample('minimal-start');
    await config('bare-basic'); await key(' ','Space',32,2); await settle(); await sample('no-source');
    await key('(','Digit9',57,8,'('); await settle(); await sample('pair');
    await key('z','KeyZ',90,2); await sample('undo-pair');
    await config('source');
    await key('a','KeyA',65,0,'a'); await settle(); await sample('typed-open');
    await key('ArrowDown','ArrowDown',40); await sample('down');
    await key('.','Period',190,0,'.'); await settle(); await sample('commit');
    await key('z','KeyZ',90,2); await sample('undo');
    await key('y','KeyY',89,2); await sample('redo');
    await key('x','KeyX',88,0,'x'); await settle(); await sample('ordinary');
    await key(' ','Space',32,2); await settle(); await sample('pointer-open');
    await click('outside'); await settle(); await sample('blur');
    await click('click'); await key(' ','Space',32,2); await settle(); await sample('refocus-open');
    await click('option'); await sample('pointer-pick');
    await key('z','KeyZ',90,2); await sample('undo-pointer');
    await config('highest'); await key(' ','Space',32,2); await settle(); await sample('explicit');
    await key('ArrowDown','ArrowDown',40); await sample('override');
    await click('click'); await key(' ','Space',32,2); await settle(); await sample('reopen');
    await config('minimal'); await sample('removed');
    await key('z','KeyZ',90,2); await sample('retained-undo');
    await key('y','KeyY',89,2); await sample('retained-redo');
    await key('(','Digit9',57,8,'('); await settle(); await sample('minimal-paren');
    await key('z','KeyZ',90,2); await sample('minimal-undo');
    await key('y','KeyY',89,2); await sample('minimal-redo');
    assert.equal(await evaluate('document.querySelectorAll(".cm-editor").length'),1);
    await evaluate('setupScene.done()');
});
