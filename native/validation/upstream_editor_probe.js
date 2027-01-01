// Injected only in marker-gated WebView and isolated loopback tests.
window.addEventListener('load', async () => {
    let stage = 'init';
    const check = value => { if (!value) throw Error(stage); };
    const api = async (path, body, method = 'POST') => {
        const reply = await fetch(path, body && {method, headers:{'Content-Type':'application/json'}, body:JSON.stringify(body)});
        check(reply.ok);
        return reply.json();
    };
    const waitFor = async fn => {
        for (let n=0; n<200; n++) {
            if (fn()) return;
            await new Promise(done=>setTimeout(done,50));
        }
        throw Error(stage);
    };
    const set = (field, value) => {
        const input = document.getElementById(field);
        input.value = value;
        input.dispatchEvent(new Event('input', {bubbles:true}));
    };
    try {
        check(window.__mathbankWriter === 'rust' && window.EditorState);
        stage='backup-status';
        switchLibraryTransferPane('import');
        const state = document.getElementById('libraryBackupState');
        await waitFor(()=>!state.textContent.startsWith('正在读取'));
        const worker = (await api('/healthz')).checks.automatic_backup;
        if (worker === 'stopped') check(state.textContent.includes('未启动自动备份'));
        else check(/自动备份/.test(state.textContent) && !state.textContent.includes('无法读取'));
        switchLibraryTransferPane('export');
        const list = q => api('/api/questions?page=1&page_size=1&q='+encodeURIComponent(q));
        const item = {content:'合成抛物线 $y=x^2$ 的顶点在哪里？', source:'回归样题',
            answer_markdown:'坐标原点', review:'初始评析', difficulty:'challenge',question_type:'detailed_answer'};
        stage='seed';
        const before=await list('合成抛物线');
        if (!before.total) await api('/api/questions',item);
        const match=await list('抛物线 坐标原点 回归样题');
        check(match.total===1);
        const id=match.items[0].id, path='/api/questions/'+id;
        check((await list('#'+match.items[0].seq_num)).items[0].id===id);
        const saved=await api(path);
        if(before.total) check(saved.review==='并行保存的评析');
        check(/^[a-f0-9]{64}$/.test(saved.edit_revision));
        stage='save-conflict-evidence';
        const duplicate={...item,answer_markdown:'待核对的不同答案'};
        const preview=(await api('/api/questions/check-duplicates',{items:[duplicate]})).items[0];
        const conflict=await fetch('/api/questions',{method:'POST',headers:{'Content-Type':'application/json'},
            body:JSON.stringify({...duplicate,duplicate_snapshot_hash:preview.snapshot_hash})});
        check(conflict.status===409);
        const proof=saveDuplicateResult(await conflict.json());
        check(proof.level===preview.level && !proof.needs_visual_review);
        check(proof.candidates[0].reasons.includes('ANSWER_DIFF'));
        renderParsedDuplicateReview([{label:'合成题',result:proof}],'single');
        const evidence=document.getElementById('parsedDuplicateReviewList').textContent;
        check(evidence.includes('答案或解析不同') && !evidence.includes('配图需人工核对'));
        const withFigure=saveDuplicateResult({candidates:[{level:'probable',score:0.84,
            reasons:['FIGURE_DIFF'],needs_visual_review:true}]});
        check(withFigure.level==='probable' && withFigure.candidates[0].score===0.84
            && withFigure.candidates[0].reasons[0]==='FIGURE_DIFF' && withFigure.needs_visual_review);
        stage='load';
        selectQuestion(saved,{silent:true});
        await waitFor(()=>EditorState.questionId===id && EditorState.editRevision===saved.edit_revision
            && document.getElementById('editContent').value===item.content
            && !document.getElementById('saveQuestionBtn').disabled);
        openQuestionEditorModal('content');
        stage='reopened-while-waiting-for-layout';
        const waitLayout=window.waitForFigureLayoutWrite;
        try {
            let release;
            window.waitForFigureLayoutWrite=()=>new Promise(done=>{release=done;});
            const pending=saveQuestion(true);
            EditorState.useQuestion(saved);
            release();
            check(!await pending);
            check(document.getElementById('toastMessage').textContent.includes('会话已变化'));
            check((await api(path)).edit_revision===saved.edit_revision);
        } finally {
            window.waitForFigureLayoutWrite=waitLayout;
        }
        const obsolete=EditorState.snapshot();
        for(const review of ['第一次评析','第二次评析']) {
            stage=review==='第一次评析'?'first-save':'second-save';
            const prior=EditorState.editRevision;
            set('editReview',review);
            if (!await saveQuestion(true)) throw Error(document.getElementById('toastMessage').textContent);
            stage+='-verify';
            const current=await api(path);
            check(current.review===review && current.difficulty==='challenge');
            check(current.edit_revision!==prior && EditorState.editRevision===current.edit_revision);
        }
        stage='late-receipt';
        EditorState.acknowledgeRevision(obsolete,'0'.repeat(64));
        check(EditorState.editRevision===(await api(path)).edit_revision);
        stage='draft';
        set('editReview','尚未提交的本地评析');
        const draft=captureEditorDraft();
        check(draft.saved_question_id===id && draft.edit_revision===EditorState.editRevision);
        const remote=await api(path,{...item,review:'并行保存的评析',expected_edit_revision:draft.edit_revision},'PUT');
        check(remote.question.edit_revision!==draft.edit_revision);
        selectDraft(draft);
        check(EditorState.questionId===id && EditorState.editRevision===draft.edit_revision);
        stage='conflict';
        check(!await saveQuestion(true));
        check(document.getElementById('toastMessage').textContent.includes('当前输入已保留'));
        check(document.getElementById('editReview').value===draft.review);
        check((await api(path)).review==='并行保存的评析');
        check((await list('第二次评析')).total===0 && (await list('抛物线 并行保存')).total===1);
        document.title='mathbank-lab:pass-editor';
    } catch (error) {
        console.error('Editor validation failed',stage,error);
        document.title='mathbank-lab:fail-'+stage;
    }
});
