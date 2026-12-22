/* One explicitly enabled, local compile at a time. No automatic window opens. */
(function () {
    'use strict';

    function create({snapshot, allowed, compile, changed, now = Date.now,
        defer = setTimeout, cancel = clearTimeout, quietMs = 1200, intervalMs = 5000}) {
        let enabled = false;
        let generation = 0;
        let timer = null;
        let job = null;
        let draft = null;
        let result = null;
        let failure = '';
        let idleUntil = 0;
        let nextStart = 0;

        function stopTimer() {
            if (timer !== null) cancel(timer);
            timer = null;
        }

        function view() {
            return {enabled, waiting: Boolean(draft && !result && !failure), compiling: job !== null,
                result, failure};
        }

        function schedule() {
            if (!draft || job || timer !== null || result || failure) return;
            timer = defer(start, Math.max(0, idleUntil - now(), nextStart - now()));
        }

        function sync(force = false) {
            const next = enabled && allowed() ? snapshot() : null;
            if (force || next?.key !== draft?.key) {
                stopTimer();
                draft = next;
                result = null;
                failure = '';
                idleUntil = now() + quietMs;
            }
            schedule();
            changed(view());
        }

        function isCurrent(entry) {
            return enabled && entry.generation === generation && allowed()
                && snapshot()?.key === entry.key;
        }

        async function start() {
            timer = null;
            if (!enabled || !allowed() || !draft || job || result || failure) return;
            const next = snapshot();
            if (next?.key !== draft.key) {
                sync();
                return;
            }
            const entry = {...draft, generation};
            job = entry;
            nextStart = now() + intervalMs;
            changed(view());
            try {
                const blob = await compile(entry);
                if (isCurrent(entry)) result = blob;
            } catch (error) {
                if (isCurrent(entry)) failure = error?.message || '无法编译成品预览。';
            } finally {
                job = null;
                sync();
            }
        }

        function setEnabled(value) {
            if (enabled === value) return;
            enabled = value;
            generation++;
            sync(true);
        }

        function ready() {
            if (!enabled || !allowed() || snapshot()?.key !== draft?.key) return null;
            return result;
        }

        return Object.freeze({view, sync, setEnabled, ready});
    }

    window.MathBankPaperLivePreview = Object.freeze({create});
})();
