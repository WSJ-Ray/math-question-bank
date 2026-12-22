# MathBank V4.0.0 对齐与验收清单

行为基线：[上游 V4.0.0](https://github.com/JudgePeach/math-question-bank/releases/tag/V4.0.0)（`85d89544458bee7b7a6a39257034847a9d38a74d`）。Rust 基线：`553b8a07c19412fedd9b5853fe816595d4a897c0`。这里列的是验收要求，不是通过报告；按功能记录实际提交、命令、结果及限制，再宣布对齐。

| 项目 | 达标条件 |
| --- | --- |
| MCP | stdio 客户端可列出并实际调用 22 项工具和 5 项模板；实例、权限、可见资料与回执一致；校订不能绕过老师确认，不将只读 HTTP Agent API 算作 MCP。 |
| MathBank Link | Android 同网、跨网及 iOS 路径用真实设备验证；设备权限可撤销；手机暂存后从试卷记录接续，未确认不写入试卷；分别核对双栏、对比和手写。只实现本地接续不等于手机连接。 |
| 讲题台 | 题库详情、智能组卷、试卷记录三入口；全屏、大字、手写、答案分栏；切题收答案，退出全屏保留题目和笔迹。 |
| 导入校对 | Word、PDF、LaTeX、Markdown 同队列默认并发 4；先完成的项目可以立即校对；用合成材料检查教师卷答案、跨页、公式还原、矢量图和选项切分。不能还原的内容保留原件待审。 |
| 检索与变式 | 跨字段多词、严格题号、主辅知识点和题文对照不回退；按可核实的相同解法或共同易错点查变式。 |
| 组卷与打印 | 本卷题文修改不回写题库，保存重开仍在；按行留白；浏览器 A4 打印和另存 PDF；教师卷分别验仅答案、题目＋答案，原生出件另验。 |
| 启动与备份 | 已有 Rust 发行入口仍不需要 Python。每日增量、每周完整备份，备份保留 30 天、最多 3 份完整备份。只在隔离副本做重建和还原测试；要验损坏和异常中断，不用旧备份覆盖现有数据。 |

先跑本地静态、单元与合成夹具，合并后从实际 WebView2 和 WebKit 入口验证。Windows x64、macOS Apple Silicon、macOS Intel，分别登记验证构建；APK/iOS 实机和跨网结果另记。仅构建通过不是实机、签名或发行通过。


## 增量备份阶段验证（开发 CLI）

只在合成夹具使用预先创建的私有绝对目录。运行 `mathbank backup-checkpoint <私有存储目录> <已验证完整备份 ZIP>` 后取得检查点 ID；用 `mathbank backup-materialize <私有存储目录> <ID> <全新 ZIP 路径>` 生成并核验副本。原生恢复仍走 `restore-copy`。此入口不扫描、不接管现有自动备份，不启动定时器，也不会自行删除旧备份。现阶段不能替代每日和每周自动运行的验收。

## 首轮集成验证（Windows，本地候选）

- `cargo test --locked --offline --manifest-path native/Cargo.toml -p mathbank-backup -p mathbank-api -p mathbank-cli -p mathbank-paper`：100 项通过，1 项需要单独配置 Poppler 的测试跳过。
- MCP 拒绝未登记题库的入口保护生效后，4 项 MCP 单元回归再次通过。
- `cargo check --locked --offline --manifest-path native/Cargo.toml -p mathbank-desktop` 和格式检查通过。编译检查不等同于 WebView2 真窗口验收。
- 汇合后 Node 9/9；真实 Chromium 加合成接口验证讲题台和手机草稿接续。变式界面与 Rust 接口分别已有合成验收，尚未跑 macOS WebKit 真机或手机跨网。
- 这不是完整 4.0.0 对齐，也不是可替换正式目录的发行包。上游手机配对、MCP 写入与批准流程、导入保真、实际打印导出、自动备份调度有未完成项；尚未推送或发布。

## 第二轮（同一独立 Windows 候选）

MCP 新增生成手动配置的命令，不写客户端配置。组卷可显式开启自动准备成品 PDF，默认关闭；桌面仍须主动打开现有 PDF 窗口，不是上游逐页内嵌。Windows MCP 回归 5/5、Node 15/15、桌面编译检查和格式检查通过；PDF 相关结果使用合成响应，未验证真实 XeLaTeX 出件和 WebView 渲染。

第三轮增加开发命令 `mathbank backup-tick <已登记库的绝对路径>`：须关闭正在使用该题库的桌面；一次调用最多生成一个日增量点和一个周完整 ZIP。只管理原生库的独立私有目录，先验证备份再登记；会报告应轮换的点，不会删除数据、安装计划任务或启用后台计时。
