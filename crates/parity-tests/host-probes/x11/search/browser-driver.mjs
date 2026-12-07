import assert from 'node:assert/strict';
import {driveBrowser} from '../browser-driver.mjs';
export default (chrome,args,url)=>driveBrowser(chrome,args,url,async ({page,evaluate,ready})=>{
    assert.equal((await page('Browser.getVersion')).product,'Chrome/159.0.8154.6');
    await ready('searchScene');
    async function key(key,code,windowsVirtualKeyCode,modifiers=0) {
        const k={key,code,windowsVirtualKeyCode,modifiers};
        await page('Input.dispatchKeyEvent',{type:'keyDown',...k});await page('Input.dispatchKeyEvent',{type:'keyUp',...k});
    }
    async function sample(label) {
        await evaluate('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        const {data}=await page('Page.captureScreenshot',{format:'png'});
        await evaluate(`searchScene.sample('${label}','${data}')`);
    }
    await key('f','KeyF',70,2);await sample('open');
    await key('F3','F3',114);await sample('bidi-first');await key('F3','F3',114);await sample('bidi-second');
    async function query(text) {await key('a','KeyA',65,2);for (const c of text) {
            const k={key:c,code:'Key'+c.toUpperCase(),windowsVirtualKeyCode:c.toUpperCase().charCodeAt(0)};
            await page('Input.dispatchKeyEvent',{type:'keyDown',text:c,...k});await page('Input.dispatchKeyEvent',{type:'keyUp',...k});
        }
        await key('F3','F3',114);}
    await query('q');await sample('selection-only');
    await query('cdefab');await sample('wrapped');await key('F3','F3',114);await sample('repeat');
    await query('q');await sample('miss');await key('Escape','Escape',27);await sample('closed');await evaluate('searchScene.finish()');
});
