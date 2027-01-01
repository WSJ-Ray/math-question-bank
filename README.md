# MathBank · 本地数学题库与组卷工作台

[中文](README.md) | [English](README_EN.md)

MathBank 面向中学数学教师。可以在本机收录、校对、分类和检索题目，选题排版，并导出试卷与答题卡。题干、原答案、教师评析、教材位置、来源及配图可以独立保留。

**当前 `main` 使用 Rust / Tauri 桌面，不提供 Python 启动入口，也不自动接管或迁移旧题库。** 当前构建是隔离候选，不等于签名发行、全平台验收或对历史工作流的全面替换。旧版资料和复验入口见[历史说明](#历史-python-资料)。

<a href="https://raw.githubusercontent.com/WSJ-Ray/math-question-bank/main/.github/media/MathBank-Rust-Performance.mp4"><img src=".github/media/MathBank-Rust-Performance.jpg" width="560" alt="打开 MathBank Rust 桌面版性能实测与操作演示视频"></a>

[Rust 桌面版性能实测与操作演示（50 秒，MP4）](https://raw.githubusercontent.com/WSJ-Ray/math-question-bank/main/.github/media/MathBank-Rust-Performance.mp4)

视频对比了 Python 版和 Rust 版为 1 万道合成题计算指纹、对 500 道合成题进行批内查重的耗时。后半段演示公式预览、检索和组卷。

## 快速开始

### 运行现成的原生候选

- **Windows x64**：把已核对的候选包置于新的独立目录，双击 `portable/MathBank.exe`。需要系统 WebView2；程序不安装系统组件。无参数启动只使用与 EXE 同目录的 `MathBank-data`：目录不存在才创建，不扫描旧题库。
- **macOS**：若已在对应 macOS 架构构建并核对 `MathBank.app`，在获准的测试环境中从 Finder 打开。无参数启动使用当前用户的 `~/Library/Application Support/local.mathbank.desktop-p10`。Apple Silicon 与 Intel 分开构建和验收；不要绕过系统签名或 Gatekeeper 检查，不把构建路径当作已发行或已实机验证。

首次验证建议指定一个**尚不存在的绝对目录**。以后用 `--library` 重开同一个已登记的试用库；先退出上一次应用，不与其他写入进程共开。

```powershell
# Windows；先把路径替换为已核对的候选目录中的实际 EXE
$Exe = 'C:\MathBank-Candidate\portable\MathBank.exe'
$Lab = Join-Path $env:TEMP ('MathBank-Lab-' + [guid]::NewGuid().ToString('N'))
& $Exe --new-library $Lab
# 正常关闭窗口后：
& $Exe --library $Lab
```

```sh
# macOS；先把路径替换为经核对的实际 .app 路径
APP="/absolute/path/to/MathBank.app"
LAB="$HOME/MathBank-Lab-$(date +%Y%m%d%H%M%S)"
"$APP/Contents/MacOS/MathBank" --new-library "$LAB"
# 正常关闭窗口后：
"$APP/Contents/MacOS/MathBank" --library "$LAB"
```

不要把 `--library` 指向正式目录、替换旧程序，或手工添加标记绕过保护。若没有启动窗口，先核对路径、目标架构及系统 WebView，再用隔离路径追加 `--check` 查看启动检查；不要切回历史启动器来打开同一目录。

### 让本机助手读取题库（Windows）

使用同一个 `MathBank.exe`：双击打开桌面；MCP 客户端用 `mcp` 参数启动它时，只通过标准输入输出通信，不打开桌面或监听端口。使用上面已登记的题库，无需另装命令行版。

在 PowerShell 中生成对应客户端的一条配置：

```powershell
& $Exe mcp-config $Lab codex | Out-Host
```

把输出的 MathBank 条目添加到客户端，不要覆盖已有配置。生成器只打印，不会修改客户端设置。手动填写时，命令是 EXE 的绝对路径，两个参数分别是 `mcp` 和已登记题库的绝对路径。另支持 `claude-code`、`claude-desktop` 和 `workbuddy`。

也可以在桌面打开「系统设置 → MCP 设置」，生成后手动复制配置到客户端；MathBank 不会自动修改客户端设置。

MCP 提供 13 个只读工具和 5 个提示模板，不能替助手写入题库。工具可以读取题文及获准的配图；若客户端使用云端模型，返回的内容可能发给模型提供商。见[原生 MCP 配置和权限](native/crates/cli/README.md#原生-mcp只读候选)。

### 从当前源码构建

在仓库根目录运行。准备本机 Rust 工具链及对应平台的编译依赖（Windows MSVC/SDK、macOS Xcode 工具链）；桌面使用系统 WebView2 或 WebKit。源码构建及包装不需要 Python 或 pip；Node.js 只用于包装和部分开发检查，不是桌面运行时。

```text
cargo build --locked --release --manifest-path native/Cargo.toml -p mathbank-desktop --bin mathbank-desktop -p mathbank-cli --bin mathbank
```

Windows 直接运行 `native\target\release\mathbank-desktop.exe`；macOS 源码产物为 `native/target/release/mathbank-desktop`。使用上面的显式隔离参数，勿把编译目录当正式题库。需要带清单的独立候选时，在干净的本机源码树运行：

```text
node native/packaging/candidate.mjs build --target x86_64-pc-windows-msvc
node native/packaging/candidate.mjs verify "<构建输出的独立候选目录>"
```

在对应 macOS 机器上分别用 `aarch64-apple-darwin`（Apple Silicon）或 `x86_64-apple-darwin`（Intel）构建。输出路径、清单和实际平台门槛见[候选包装](native/packaging/README.md)与[平台验收](native/validation/p11_platform_gate.md)。清单核验不等于签名或运行验收。

本地安装包使用干净源码和已备好的离线依赖。Windows x64 上用 `node native/packaging/installer.mjs windows` 生成当前用户安装包，需预装 Inno Setup 6。在 Mac 上用 `node native/packaging/installer.mjs dmg` 生成本机架构的 DMG。两者均输出到 `Release_Output` 下的新目录，仅供本地验证，未经签名或公证。

## 日常工作

在**设置 → 关于 → 立即检查更新**查询 [WSJ-Ray 的 GitHub Releases](https://github.com/WSJ-Ray/math-question-bank/releases) 上的正式版本。发现更新后，可打开发布页查看说明并选择对应平台的安装包。检查更新只读取发布信息，安装由你手动完成。

题库和组卷的快捷搜索会匹配所有词，词可以分布在题干、答案、评析和来源等不同字段。中文和公式可直接搜索。输入完整的 `#题号` 可定位当前显示序号。题目变动后，临时索引更新期间仍按当前题库内容检索。

1. 在**题库管理**录题，检查公式、图片、来源和教材位置。题号随排序变化，关联、试卷与 Agent 使用稳定 ID。保存时如提示题目已被修改，当前输入会保留。先暂存草稿，再打开最新题目核对。新版关联草稿也会检查编辑时的题目版本。查重提示会列出答案、配图等差异，请逐项核对。
2. 在**导入中心**用支持的 Markdown、TeX 或 Word 原件生成待审材料。Word 能核对有证据的正文、公式和配图；不能确认的内容保留原件或预览，不当作已识别题目。批量队列只有点击入库才写题库，断线按原请求查，不自动重复提交。
3. 在**组卷**选择题目、编辑卷面和分值，点击题卡上的「插入分页」，下一题会在本题留白后另起一页。「取消分页」可恢复自动排版。保存试卷会保留分页设置。A4 打印、PDF、Word 和 TeX 正文及含题教师卷沿用此设置，仅答案模式与独立 A3 答题卡单独排版。实际 PDF、DOCX 与预览分别核对。PDF 输出通常需要本机 XeLaTeX；可编辑公式的 Word 导出通常需本机 Pandoc，缺组件会提示，不自动下载安装。
4. 在**系统设置 → 题库分享**中筛选、预览和导入题目。分享 ZIP 不含试卷等完整题库状态，重复追加同一包需另行确认。分享前请核对来源、配图和许可。分享导入和自动备份共用同一题库当天首次核验的恢复点，时间可能早于首次导入。批次之间有重要改动时，请另做完整备份。若回执提示缺图，恢复后仍须补齐。

解题、单题 OCR、手动 TikZ 绘图、文字分类和试卷导出默认使用原生引擎，无需在设置中开启。组卷默认在本地筛选。要让模型复核，请将组卷中的「选题方式」改为「模型复核」。确认后才会向已配置的模型发送选题要求和候选题文字，可能产生费用。取消后不会发送或加入题目。

最低便携包不捆绑 MuPDF 或 Poppler；PDF 原件保留、已核对历史资料的只读找回与 PDF 拆题是不同功能。可选本机组件只打开其实际支持范围，不能承诺扫描页、旧任务或所有公式可恢复。「OCR 原图本地核对」只核对和显示原图，不识字或重绘。模型辅助功能仅使用目前明确支持且已配置的入口；未知结果不自动重发。见[功能边界和实际验收](native/validation/p10_status.md)。

## 本机网页、CLI 与备份

桌面不启用网页服务；可选的 Axum 入口只监听回环地址。使用源码构建的 `mathbank` CLI，运行前关闭打开同一试用库的桌面。下例使用上面的 Windows `$Lab`：

```powershell
$Cli = '.\native\target\release\mathbank.exe'
& $Cli search $Lab -q '函数' -n 3 --format json
& $Cli serve $Lab --port 8000
# 在同一电脑打开 http://127.0.0.1:8000/；检索本身不需要服务。
```

macOS 用 `native/target/release/mathbank`。只读 Agent API 可让备课工具读取候选题、题干及有权限的配图；不要将测试服务绑定到公网。更多参数见[原生 CLI](native/crates/cli/README.md)。

- 保留原程序、原题库、浏览器配置和独立备份。不要覆盖解压，不要把旧目录直接交给原生程序；详见[覆盖升级说明](覆盖升级说明.txt)。
- 原生 CLI 可执行 `backup <隔离库绝对目录> <新ZIP绝对路径>` 和 `verify-backup <ZIP路径>`。恢复应先核对 ZIP，再只恢复到独立副本；不要覆盖原库。`restore-copy <独立容器绝对路径> <ZIP绝对路径>` 会生成恢复子目录，不能视为自动登记或切换。
- 当前源码的桌面应用和显式启动的 `serve` 在运行约一分钟后检查当天备份。到**系统设置 → 题库分享 → 导入分享包**点击「刷新备份状态」查看最近一次检查结果。按本机自然日复用已核验的恢复点，失败会延迟重试。退出后检查停止。只读 Agent、MCP 和 `--check` 不启动备份。关库后可用 `backup-tick <隔离库绝对目录>` 手动执行一次检查和轮转。
- 自动备份位于题库下的 `.system_generated/automatic-backup-v4/`。保留最近 7 个自然日和最多 3 个周恢复点，通常保留不超过 30 天。周完整 ZIP 从至少 7 天前的完整日点重建，保留原备份时间。新完整包核验通过前保留最后一份独立包。轮转仅清理已登记的过期自动备份和不再被引用的专用块。请单独保管手工备份。
- 新增量会复用 SQLite 页和未变的配图。请保留整个增量目录，单独的清单无法还原数据。以导入回执或 `index.json` 中的增量 ID 执行 `backup-materialize <incremental绝对目录> <ID> <新ZIP绝对路径>`，再用 `verify-backup` 核验。当前程序可读旧检查点。回退前请先重建并另存所需的完整 ZIP，勿将新索引交给旧程序轮转。
- 题库备份不等于完整工作环境。配置及密钥、浏览器草稿和选题篮、原始文档、旧项目工作稿和外置目录须各自保护；密钥不能加入分享包或提交到 Git。回退前先另存新版新增数据。参见[合成迁移与回退预演](native/validation/p11_copy_rehearsal.md)，该预演不是正式迁移授权。

## 历史 Python 资料

旧 Python/FastAPI 启动器、依赖安装、旧教程和旧测试在本分支不再可运行。只需复查历史时，另建一个**不包含真实题库**的固定工作树：

```text
git worktree add --detach ../mathbank-python-history 9ffe3ee54430db0b7055ddc6a61da27410180cff
```

仅在那个目录阅读旧 README 及执行旧命令。不要把 Python、锁文件、启动脚本或旧测试复制回现在的 `main`。部分报告另标明 P0 或其他比较器提交，用于辨认当时的证据，不代表当前程序依赖 Python。详见[当前和历史验收入口](native/validation/README.md)。

[GNU AGPLv3 许可证](LICENSE)。
