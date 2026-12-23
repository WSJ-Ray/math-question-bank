import test from 'node:test';
import assert from 'node:assert/strict';
import vm from 'node:vm';
import {readFileSync} from 'node:fs';

const source=readFileSync(new URL('../../static/js/settings-mcp.js',import.meta.url),'utf8');
function fixture({desktop=true,pipe=true}={}) {
    const nodes=new Map(),pending=[],writes=[],exec=[];
    const node=id=>{
        if(nodes.has(id)) return nodes.get(id);
        const n={hidden:true,disabled:false,value:'',textContent:'',attrs:{},events:{},
            classList:{remove(){}},setAttribute(k,v){this.attrs[k]=v;},
            addEventListener(k,v){this.events[k]=v;},focus(){this.focused=true;},select(){this.selected=true;}};
        nodes.set(id,n);return n;
    };
    const clipboard={writeText:async s=>{writes.push(s);}};
    const doc={getElementById:node,execCommand:arg=>{exec.push(arg);return false;}};
    const invoke=(command,args)=>new Promise((resolve,reject)=>pending.push({command,client:args.client,resolve,reject}));
    const win={__mathbankDesktop:desktop,__TAURI__:pipe?{core:{invoke}}:{}};
    vm.runInNewContext(source,{window:win,document:doc,navigator:{clipboard},fetch:()=>assert.fail('HTTP is forbidden')});
    const client=node('mcpSettingsClient'),preview=node('mcpSettingsPreview'),copy=node('mcpSettingsCopy'),retry=node('mcpSettingsRetry'),
          status=node('mcpSettingsStatus'),panel=node('settings-tab-mcp');
    client.value='codex'; return {settings:win.MathBankMcpSettings, trigger:node('btn-settings-mcp'), client,preview,copy,retry,status,panel,clipboard,pending,writes,exec};
}
test('no desktop bridge: no visible client control, no configuration or network request',()=>{
    for(const opt of [{desktop:false},{pipe:false}]){
        const f=fixture(opt); assert.equal(f.settings,undefined); assert.equal(f.trigger.hidden,true); assert.equal(f.pending.length,0);
    }
});
test('last selection wins; closing clears previews and rejects late completions',async()=>{
    const f=fixture();const first=f.settings.open();f.client.value='claude-code';
    const next=f.client.events.change(); assert.deepEqual(f.pending.map(p=>p.client),['codex','claude-code']);
    assert(f.pending.every(p=>p.command==='mcp_client_config')); assert.equal(f.copy.disabled,true);
    f.pending[1].resolve('second client');await next;f.pending[0].resolve('first client');await first;
    assert.equal(f.preview.value,'second client');assert.equal(f.copy.disabled,false);assert.equal(f.panel.attrs['aria-busy'],'false');
    const last=f.client.events.change();f.settings.leave();f.pending[2].resolve('closed');await last;
    assert.equal(f.preview.value,''); assert.equal(f.copy.disabled,true);assert.deepEqual(f.writes,[]);
});
test('native failure clears copyable text and explicit retry recovers; no automatic writes',async()=>{
    const f=fixture();const good=f.settings.open();f.pending[0].resolve('old');await good;
    const bad=f.client.events.change();assert.equal(f.preview.value,'');f.pending[1].reject(Error('synthetic failure'));await bad;
    assert.equal(f.retry.hidden,false); assert.equal(f.copy.disabled,true);await f.copy.events.click();assert.deepEqual(f.writes,[]);
    const again=f.retry.events.click();f.pending[2].resolve('fresh');await again;
    assert.equal(f.preview.value,'fresh');assert.equal(f.retry.hidden,true);assert.deepEqual(f.writes,[]);
});
test('a denied synthetic clipboard write falls back to manual selection without claiming success',async()=>{
    const f=fixture();const open=f.settings.open();f.pending[0].resolve('test text');await open;
    f.clipboard.writeText=async()=>{throw Error('denied');};await f.copy.events.click();
    assert.equal(f.preview.selected,true);assert.equal(f.preview.focused,true);assert.deepEqual(f.exec,['copy']);
    assert.match(f.status.textContent,/手动复制/);assert.doesNotMatch(f.status.textContent,/已复制/);
});
