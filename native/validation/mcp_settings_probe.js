// Embedded only in a lab-marked example, never enabled by the desktop binary.
window.addEventListener('load', async () => {
    let stage = 'desktop';
    const el = id => document.getElementById(id);
    const until = async predicate => {
        for (let i=0;i<150;i++) { if(predicate()) return; await new Promise(ok=>setTimeout(ok,40)); }
        throw new Error('timeout');
    };
    const check = value => { if (!value) throw new Error('assertion'); };
    const pathKey = value => value.replace(/^\\\\\?\\/,'').replaceAll('/','\\').toLowerCase();
    const copies = [];
    try {
        // A test-only clipboard sink; refuse all legacy copies to the native clipboard.
        Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText: async t=>{copies.push(t);}}});
        const originalExec = document.execCommand.bind(document);
        document.execCommand = (cmd,...args) => cmd.toLowerCase()==='copy' ? false : originalExec(cmd,...args);
        const seen=[];
        const originalFetch=window.fetch.bind(window);
        window.fetch=(req,...args)=>{seen.push(String(req?.url??req));return originalFetch(req,...args);};
        const button=el('settingsOpenBtn') || el('appNavSettings');
        const tab=el('btn-settings-mcp'), pane=el('settings-tab-mcp'),
              client=el('mcpSettingsClient'), preview=el('mcpSettingsPreview'), copy=el('mcpSettingsCopy');
        check(window.MathBankClient?.desktop && button && tab && pane && client && preview && copy);
        stage='open';
        button.click();
        await until(()=>el('settingsModal').getBoundingClientRect().height>0 && tab.getClientRects().length>0);
        tab.click(); await until(()=>pane.getClientRects().length>0 && preview.value && !copy.disabled);
        const select=name=>{client.value=name; client.dispatchEvent(new Event('change',{bubbles:true}));};
        function parse(name,t) {
            if(name==='codex') {
                const l=t.trim().split(/\r?\n/); check(l.length===3 && l[0]==='[mcp_servers.mathbank]' && l[1].startsWith('command = ') && l[2].startsWith('args = '));
                return {command:JSON.parse(l[1].slice(10)),args:JSON.parse(l[2].slice(7))};
            }
            return JSON.parse(t).mcpServers.mathbank;
        }
        const config = async name => {
            await until(()=>client.value===name && preview.value && !copy.disabled);
            const row=parse(name,preview.value); check(pathKey(row.command)===pathKey(window.mathbankSettingsFixture.exe));
            check(row.args.length===2 && row.args[0]==='mcp' && pathKey(row.args[1])===pathKey(window.mathbankSettingsFixture.bank));
            check(name==='claude-code'||name==='workbuddy'?row.type==='stdio':row.type===undefined);
            check(preview.readOnly);
        };
        stage='four-configs'; check(client.value==='codex'); await config('codex');
        for(const name of ['claude-code','claude-desktop','workbuddy']) {
            select(name); check(copy.disabled && !preview.value); await config(name);
        }
        stage='switch-race'; select('claude-code'); select('codex'); await config('codex');
        await new Promise(ok=>setTimeout(ok,80)); await config('codex');
        stage='explicit-copy'; check(copies.length===0); copy.click();
        await until(()=>copies.length===1); check(copies[0]===preview.value);
        stage='bad-client'; const extra=document.createElement('option'); extra.value='unrecognized'; client.append(extra);
        select('unrecognized'); await until(()=>!preview.value && copy.disabled);
        await new Promise(ok=>setTimeout(ok,80)); check(!preview.value && copy.disabled && copies.length===1);
        stage='recovery'; select('claude-desktop'); await config('claude-desktop');
        check(!seen.some(url=>/\/api\/[^?#]*mcp/i.test(url)));
        document.title='mathbank-lab:pass-settings';
    } catch (e) {document.title='mathbank-lab:fail-'+stage+'-'+String(e?.name||'error').replace(/\W/g,'');}
});
