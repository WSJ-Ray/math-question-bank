# MathBank Link: desktop draft handoff / 手机选题的桌面接续

本变更只实现已经暂存的选题在原生桌面的接续。试卷记录中仅在当前已打开的隔离库有有效草稿时显示「接续手机选题」。老师确认后按原顺序加入选题篮，不保存试卷或增加使用次数；已有卷面的同题分值、卷名与模板不覆盖。空卷采用手机草稿的卷名、模板及分值。丢题、重复操作、200 题上限或加载期间的编辑都不会造成部分合并。

Only the verified local desktop window can list a basket in the active library. The optional HTTP and Agent APIs do not expose this feature. The reader accepts the V4.0.0 per-owner basket format, bounds all reads, rejects symlinks/reparse points and validates stable IDs, order, and scores. It does not read pairing keys or grant records, search for legacy libraries, or create directories. No data is sent to a model or server.

**Not enabled:** This slice does not pair a phone, start a listener, enable LAN/Tailscale, stage a new basket from a phone, ship an Android package, or provide iOS/foldable client acceptance. Do not copy a basket from a different library: integer question IDs are library-local. Use synthetic fixtures in an isolated test library for verification.

Reference: [upstream V4.0.0 Link guide](https://github.com/JudgePeach/math-question-bank/blob/V4.0.0/mobile-link/README.md); the desktop merge UI adapts [the matching upstream records entry point](https://github.com/JudgePeach/math-question-bank/blob/V4.0.0/static/js/paper.js).

- Backend contract: `cargo test --locked --manifest-path native/Cargo.toml -p mathbank-api mobile_drafts`.
- Browser acceptance (Playwright with Chromium already installed; synthetic IPC responses only): `node native/validation/v4_mobile_drafts_browser.cjs`. To select an existing browser executable, set `CHROMIUM_BIN`.
