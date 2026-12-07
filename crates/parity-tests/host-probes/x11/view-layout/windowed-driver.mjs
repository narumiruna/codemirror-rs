import assert from 'node:assert/strict';
import {driveBrowser} from '../browser-driver.mjs';
export default (chrome,args,url)=>driveBrowser(chrome,args,url,async({page,evaluate,ready})=>{
    assert.equal((await page('Browser.getVersion')).product,'Chrome/159.0.8154.6');
    await ready('scene');await page('Accessibility.enable');
    const sample=async phase=>{
        await evaluate('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(()=>requestAnimationFrame(r))))');
        const {nodes}=await page('Accessibility.getFullAXTree');
        const buttons=nodes.filter(n=>!n.ignored && n.role?.value==='button');assert.ok(buttons.length<=1);
        await evaluate(`scene.sample('${phase}',${JSON.stringify(buttons[0]?.name.value??null)})`);
    };
    await sample('initial');await evaluate('scene.reveal(false)');await sample('near');
    const [x,y]=await evaluate('scene.point()');for(const type of ['mousePressed','mouseReleased']) await page('Input.dispatchMouseEvent',{type,x,y,button:'left',clickCount:1});
    await sample('clicked');await evaluate('scene.edit()');await sample('mapped');
    await evaluate('scene.change("Inspect mapped row")');await sample('updated');
    await evaluate('scene.change("Inspect mapped row")');await sample('equal');
    await evaluate('scene.resize(true)');await sample('tall');await evaluate('scene.resize(false)');await sample('short');
    await evaluate('scene.reveal(true)');await sample('far');
    await evaluate('scene.reveal(false)');await sample('back');
    await evaluate('scene.change(null)');await sample('removed');
    for(const phase of ['text','select']) {
        await evaluate(`scene.${phase}()`);await evaluate('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        const {nodes}=await page('Accessibility.getFullAXTree');
        const field=nodes.find(n=>!n.ignored && n.role?.value==='textbox');
        const prop=k=>field.properties.find(p=>p.name===k)?.value?.value;
        const [anchor,head,raw]=await evaluate('scene.selection()');
        const text=field.value.value.toWellFormed();
        const scalar=i=>[...text.slice(0,i)].length;
        const line=`ax ${phase} focus=${prop('focused')} multiline=${prop('multiline')} editable=${Boolean(prop('editable'))} value=${JSON.stringify(text)} selection=${scalar(anchor)}..${scalar(head)} units=${anchor}..${head} raw=${raw}`;
        await evaluate(`scene.record(${JSON.stringify(line)})`);
    }
    await evaluate('scene.done()');
});
