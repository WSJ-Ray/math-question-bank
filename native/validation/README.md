# 原生验证索引

当前 `main` 只使用原生应用与开发验证入口。以下命令在仓库根目录运行；不访问正式库、不启旧服务、不调用实际供应商。测试数据、打包暂存、截图和诊断输出留在本机隔离目录，不纳入发布包。

## 当前入口

```text
cargo fmt --manifest-path native/Cargo.toml --all --check
cargo test --locked --manifest-path native/Cargo.toml
cargo build --locked --release --manifest-path native/Cargo.toml -p mathbank-desktop --bin mathbank-desktop -p mathbank-cli --bin mathbank
node native/packaging/candidate.mjs verify "<已构建的独立候选目录>"
```

### 上游组卷、检索、编辑及备份回归

本轮从上游 `85d8954` 对照至 `eeebc8cb30e9d0a9fde1b5df383adacab6c4e823`。源码按功能移植，Git 共同祖先早于这个行为基线。保留本分支的 Rust/Tauri 入口、只读助手、离线组件检查和本地验证流程。

- 浏览器使用已安装的 Playwright。设置 `CHROMIUM_PATH` 指向本机浏览器后执行 `node native/validation/upstream_paper_browser.mjs`。该用例检查不完整的 19 题模板、题后分页、公式节点复用、0 分、题篮增删，以及学生卷和两种教师卷的打印 DOM。
- WebView2 使用 `cargo build --locked --manifest-path native/Cargo.toml -p mathbank-desktop --example desktop_probe`。在系统临时目录新建隔离库，使用 `--new-library <绝对目录> --check` 初始化。仅在此合成库根目录创建内容为 `upstream-paper-fixture` 的 `.desktop-validation` 文件，UTF-8 无 BOM 和换行。两次执行 `desktop_probe.exe --library <绝对目录>`，每次应输出 `pass-paper`。示例会写合成题和试卷，不进入发行包。
- 已有 XeLaTeX、Pandoc 和 pdftotext 时执行 `cargo test --locked --manifest-path native/Cargo.toml -p mathbank-paper upstream_bundle -- --ignored`，检查两份 PDF 的实际分页与答案边界，以及 DOCX 内的 OMML、图像附件与段前分页。独立运行此测试以避免并发导出锁冲突。
- 编辑和检索用 `node native/validation/upstream_editor_browser.mjs <桌面程序路径> <CLI路径>`。该用例在临时合成库上两次核对跨字段检索、显示题号、答案差异、连续保存、迟到回执和旧草稿冲突，并等待实际的后台检查周期。退出后用 CLI 检查当天复用、重建和整包校验。WebView2 使用另一个空合成库和上述探针，把标记内容改成 `upstream-editor-fixture`，连续两次应输出 `pass-editor`。
- `cargo test --locked --manifest-path native/Cargo.toml --workspace --all-targets` 覆盖索引建立、刷新期间的读快照、超大候选回退、乱序题号、图片角色、查重证据、导入中断与重启、自动轮转和损坏拒绝。Windows 已安装同一版本的 Poppler 工具时，将 `MATHBANK_POPPLER_BIN` 设为包含 pdfinfo 和 pdftotext 的本地绝对目录，另跑 `cargo test --locked --manifest-path native/Cargo.toml -p mathbank-api windows_poppler -- --ignored`。
- 完整 ZIP 沿用 v1–v3 契约。原生增量检查点 v1 按固定块重建，v2 读取原页目录，v3 用压缩页包和按 ZIP 成员分块的配图，大清单共享索引分片。旧自动索引 v1 经全量重建核验后才登记为 v2，损坏时保留原件。切回旧程序前用当前版本的 `backup-materialize` 重建所需 ZIP 并用 `verify-backup` 复核。只在新目录演练 `restore-copy`，不对原库回填或切换。

实际操作和包定位见[使用说明](../../README.md)与[打包](../packaging/README.md)。Windows 本机可运行 `node native/validation/no_python_windows_smoke.mjs "<独立候选目录>"`，并结合 [P11 平台门槛](p11_platform_gate.md) 核对实际 EXE、WebView2、绝对隔离库路径、重开与数据边界。宿主隔离检查不能代替干净客体或 macOS Intel/Apple Silicon 的实机验收；验证结果必须绑定实物摘要。

当前 [P10 范围与剩余缺口](p10_status.md) 和 [P11 平台门槛](p11_platform_gate.md) 会引用旧报告作为证据，不代表报告中每支驱动已经迁移。

## 历史 Python 报告

带历史说明的阶段报告保留当时的实测范围、固定样本和复验线索。它们列出的 `python`、`pytest`、旧启动器和旧打包命令，在当前 `main` 已不提供，**不是暂缺依赖，也不表示那些专项已移植**。需执行时，先另建独立历史工作树：

```text
git worktree add --detach ../mathbank-python-history 9ffe3ee54430db0b7055ddc6a61da27410180cff
```

仅在历史工作树按其中的 README、依赖和专项说明运行。不要复制真实库或将已删除的脚本、依赖、运行时装回当前分支。报告中出现的 P0 Python 对照 `7522ac3aa20f3cfe58eec81697a5934f3568fe8a`、某一候选源码或固定上游 SHA 是试验比较对象，不替代上面的历史工作树入口或当前包的来源验证。旧报告通过不转记为新主线、当前二进制或其他平台的通过。
