// Manual Linux/Chromium smoke: node native/validation/v4_variants_browser.mjs.
// Runs the shipped paper.js in a fresh local profile with synthetic HTTP responses.
import {mkdtempSync,writeFileSync,readFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {spawn} from 'node:child_process';
import assert from 'node:assert/strict';
const dir=mkdtempSync(join(tmpdir(),'mathbank-variants-'));
let browser;
try {
  const script=new URL('../../static/js/paper.js',import.meta.url);
  assert.match(readFileSync(script,'utf8'), /class="paper-find-variants glass-btn"[\s\S]{0,140}window\.findPaperVariants/);
  const html=`<!doctype html><meta charset="utf-8"><body data-workspace="paper"><button id="open" type="button" onclick="window.findPaperVariants(1).catch(e=>fixtureErrors.push(e.message))">找变式</button><output id="result"></output>
  <script>window.fixtureErrors=[];window.bindQuestionFilterPopover=()=>{};onerror=(msg)=>fixtureErrors.push(String(msg));onunhandledrejection=e=>fixtureErrors.push(String(e.reason));</script><script>${readFileSync(script,'utf8').replace(/<\/script/gi,'<\\\\/script')}</script><script>
  window.KnowledgePointState={filter:()=>({})};
  window.activeCurriculumVersion='A';
  const seed={id:1,seq_num:1,content:'原题',selection_revision:'seed',question_type:'detailed_answer'};
  const candidate={id:2,seq_num:2,content:'变式',selection_revision:'initial',question_type:'detailed_answer',
    variant_match:{reasons:[{kind:'method',label:'错位相减',seed:{field:'answer_markdown',quote:'用错位相减。'},candidate:{field:'answer_markdown',quote:'先错位相减再整理。'}}]}};
  let calls=0;window.fetch=async (url,opts)=>{
    if(url!=='/api/paper/variants')throw Error('Unexpected HTTP call');
    const request=JSON.parse(opts.body);if(request.ai_review||request.question_id!==1)throw Error('wrong request');
    ++calls;return {ok:true,json:async()=>({status:'success',seed,data:[structuredClone(candidate)]})};
  };
  const tick=()=>new Promise(r=>setTimeout(r,12));
  const expect=(condition,msg)=>{if(!condition)throw Error(msg)};
  const until=async pred=>{for(let i=0;i<120&&!pred();++i)await tick();};
  window.addEventListener('load',async()=>{try{
    const launch=async()=>{await until(()=>!document.querySelector('#paperVariants'));document.querySelector('#open').click();await until(()=>document.querySelector('#paperVariants input'));const d=document.querySelector('#paperVariants');expect(d?.open,'no dialog, calls='+calls+' workspace='+PaperStore.activeWorkspace+' '+fixtureErrors.join(' / '));return d};
    const pick=d=>{d.querySelector('input').click();};
    const choose=d=>d.querySelector('footer button:last-child').click();
    let d=await launch();expect(d.textContent.includes('先错位相减再整理。'),'missing paired quote');
    expect(PaperStore.cart.length===0,'lookup changed cart');
    pick(d);d.querySelector('footer button:nth-child(2)').click();await tick();expect(!PaperStore.cart.length,'cancel changed cart');
    d=await launch();pick(d);candidate.selection_revision='edited';choose(d);await tick();
    expect(d.open&&d.textContent.includes('已变化')&&!PaperStore.cart.length,'stale version accepted');
    d.close();await tick();d=await launch();pick(d);choose(d);await tick();
    expect(!d.open&&PaperStore.cart.length===1&&PaperStore.cart[0].id===2,'confirmed question was not adopted');
    expect(calls===5,'unexpected requests '+calls);
    document.querySelector('#result').textContent='PASS: preview / cancel / stale rejection / confirmed adoption';
  }catch(e){document.querySelector('#result').textContent='FAIL: '+e.message;}});
  </script></body>`;
  const file=join(dir,'smoke.html');writeFileSync(file,html);
  const profile=join(dir,'profile');
  browser=spawn(process.env.CHROMIUM||'chromium',['--headless','--disable-gpu','--no-sandbox','--disable-dev-shm-usage','--no-first-run',
    '--disable-background-networking','--remote-debugging-address=127.0.0.1','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'],{stdio:'ignore'});
  let spawnError;browser.once('error',err=>{spawnError=err;});
  const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
  let port;for(let i=0;i<200&&!port;i++){if(spawnError)throw spawnError;
    try{port=readFileSync(join(profile,'DevToolsActivePort'),'utf8').split('\n')[0]}catch{await delay(30);}}
  assert.ok(port,'browser startup timed out');
  const targets=await (await fetch('http://127.0.0.1:'+port+'/json/list')).json();
  const ws=new WebSocket(targets.find(t=>t.type==='page').webSocketDebuggerUrl);
  await new Promise((resolve,reject)=>{ws.onopen=resolve;ws.onerror=reject;});
  let sequence=0;const pending=new Map();
  ws.onmessage=e=>{const msg=JSON.parse(e.data);
    if(!pending.has(msg.id))return;
    const [ok,fail]=pending.get(msg.id);pending.delete(msg.id);if(msg.error)fail(Error(msg.error.message));else ok(msg.result);};
  const command=(method,params={})=>new Promise((ok,fail)=>{const id=++sequence;pending.set(id,[ok,fail]);ws.send(JSON.stringify({id,method,params}));});
  await command('Page.navigate',{url:pathToFileURL(file).href});let result;
  for(let i=0;i<200&&!result;i++){await delay(35);const read=await command('Runtime.evaluate',{expression:"document.querySelector('#result')?.textContent",returnByValue:true}); result=read.result?.value;}
  ws.close();assert.ok(result?.startsWith('PASS:'),result||'test did not finish');console.log(result);
}finally{
  if(browser && browser.exitCode===null && !browser.signalCode){const closed=new Promise(r=>browser.once('exit',r));browser.kill('SIGTERM');await Promise.race([closed,new Promise(r=>setTimeout(r,1000))]);}
  rmSync(dir,{recursive:true,force:true,maxRetries:3,retryDelay:100});
}
