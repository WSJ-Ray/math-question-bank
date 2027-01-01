// Compiled solely into the marker-gated desktop validation example.
window.addEventListener('load', async () => {
    let stage = 'init';
    const check = ok => { if (!ok) throw Error(stage); };
    const until = async fn => {
        for (let n = 0; n < 200; ++n) {
            if (fn()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error(stage);
    };
    const api = async (path, obj) => {
        const response = await fetch(path, obj && {
            method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(obj)
        });
        check(response.ok);
        return response.json();
    };
    try {
        check(window.MathBankClient?.desktop);
        stage='synthetic';
        const records = await api('/api/papers');
        if (!records.data.length) {
            const questions=[];
            for (const type of ['single_choice','detailed_answer']) {
                const row=await api('/api/questions',{content:type+' $x^2$',question_type:type,difficulty:'normal'});
                questions.push({id:row.question.id,score:0,page_break_after:!questions.length});
            }
            await api('/api/paper/save',{title:'合成分页',paper_type:'exam_19',questions});
        }
        stage='records';
        document.getElementById('appNavRecords').click();
        const load=()=>document.querySelector('.saved-paper-load-action');
        await until(load);
        load().click();
        stage='manual';
        const second=()=>document.querySelector('[data-paper-manual-start] .paper-q-item .katex');
        await until(second);
        const math=second();
        const numbers=Array.from(document.querySelectorAll('.a4-paper-sheet .paper-question-number'), n=>n.textContent);
        check(numbers.join(',')==='1.,15.');
        stage='toggle';
        const toggle=()=>document.querySelector('[data-paper-break-after]').click();
        toggle();
        await until(()=>document.querySelectorAll('.a4-paper-sheet').length===1);
        check(math.isConnected && PaperStore.cart.every(q=>q.score===0));
        toggle();
        await until(second);
        document.title='mathbank-lab:pass-paper';
    } catch(e) {document.title='mathbank-lab:fail-'+stage;}
});
