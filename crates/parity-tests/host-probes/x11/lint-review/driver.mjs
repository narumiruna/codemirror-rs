import {setTimeout as delay} from 'node:timers/promises';
import {driveBrowser} from '../browser-driver.mjs';

export default (chrome,args,url)=>driveBrowser(chrome,args,url,async ({page,evaluate,ready})=>{
    await ready('review');
    const snap=()=>evaluate('review.snapshot()');
    async function move(point) {
        await page('Input.dispatchMouseEvent',{type:'mouseMoved',...await evaluate(point)});
    }
    async function key(key,code,windowsVirtualKeyCode,modifiers=0){
        for(const type of ['keyDown','keyUp']) await page('Input.dispatchKeyEvent',{type,key,code,windowsVirtualKeyCode,modifiers});
        await snap();
    }
    await snap();
    await move('review.at("marker")');
    await move('review.at("peer")');
    await delay(360); await snap(); // Cancelled entry cannot open.
    await move('review.at("marker")');
    for(let i=0;i<80 && !await evaluate('!!document.querySelector(".cm-tooltip-lint strong")');i++) await delay(10);
    await snap();
    await move('review.margin(8)'); await snap();
    await move('review.at("tip")'); await snap();
    await move('review.at("peer")'); await snap();
    await key('F2','F2',113);
    await key('M','KeyM',77,10);
    await key('End','End',35);
    await key('Enter','Enter',13);
    await key('Backspace','Backspace',8); // User deletion is read-only.
    await key('M','KeyM',77,10); // Refocus an already open list.
    await key('p','KeyP',80); // Explicit action dispatch is not user typing.
    await key('Escape','Escape',27);
    await key('M','KeyM',77,10); // Recreated row renders from the new view.
    const close=await evaluate('review.at("close")');
    for(const type of ['mousePressed','mouseReleased']) await page('Input.dispatchMouseEvent',{type,...close,button:'left',clickCount:1});
    await snap();
    await evaluate('review.finish()');
});
