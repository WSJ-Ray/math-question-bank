# 原生 MathBank CLI（隔离试用）

Windows 桌面版已包含 MCP。只有使用本页的独立命令行工具（如 `search`、`serve`）时，才需要从工作区根目录另行构建 CLI：

    cargo build --locked --release --manifest-path native/Cargo.toml -p mathbank-cli --bin mathbank

Windows 示例（先使用合成库或明确的隔离副本）：

    native\target\release\mathbank.exe --help
    native\target\release\mathbank.exe search --help
    native\target\release\mathbank.exe search "D:\MathBank 隔离库" -q 函数 -n 3
    native\target\release\mathbank.exe search "D:\MathBank 隔离库" --seq-nums "#12,34" --profile teaching --format=json
    native\target\release\mathbank.exe search "D:\MathBank 隔离库" --assets --ids 12 --format=json

macOS 用原生编译生成的 `native/target/release/mathbank`，不加 `.exe`。此处不是 macOS 实机验收记录。

当前检索入口是 `mathbank search <现有 Schema 16 隔离库的绝对目录>`；不需要 Python 或启动服务。默认输出 Markdown（每页 50 条，默认不显示答案）；JSON 默认每页 20 条，返回候选摘要。保持可重复的 `--include`、`--exclude`、`--knowledge-point`，以及显式 `-n -1` 的第一页全量入口。网页题号 `--seq-nums` 与内部 ID `--ids` 不混用。JSON 参数错误用 stdout 返回 `{"status":"error","error":{"type":"…","message":"…"}}`，退出码 2；未命中仍退出 0。读取不会创建数据库、应用迁移、写回配置或恢复图片。

可选本机网页服务须显式运行：`mathbank serve <绝对隔离库目录> [--port <1..65535>]`。只监听回环地址；与只读检索是不同进程入口。按需构建 `-F mupdf` 时，使用经过验证的匹配 SDK 并遵守 MuPDF 运行库和发行边界。

## 备份和恢复到副本

以下 PowerShell 示例使用已关闭的隔离库。先将 `$Lab`、`$Output`、`$Container` 分别指向库、独立输出目录和独立恢复容器。三个目录均须已存在，输出 ZIP 须使用新文件名。

```powershell
$Cli = '.\native\target\release\mathbank.exe'
$Zip = Join-Path $Output 'manual.zip'
& $Cli backup $Lab $Zip
if ($LASTEXITCODE) { throw '备份失败' }
& $Cli verify-backup $Zip
if ($LASTEXITCODE) { throw '核验失败' }
& $Cli restore-copy $Container $Zip
```

恢复操作会在容器的 `.system_generated/native-validation/` 下新建子目录。检查返回的 `lab`、`row_counts`、`assets_complete` 和 `missing_upload_count`。缺图时严格备份会停止。显式选择 `backup ... --allow-missing` 只允许登记真正缺失的图片，不能跳过损坏的索引、目录身份或摘要检查。

桌面和 `serve` 运行期间会检查当天恢复点。只读检索、MCP 和单题保存不触发备份。闭库后执行 `backup-tick $Lab` 会检查并轮转自动备份。请先保存独立副本，保留整个自动备份目录。核对回执中的 `backup` 或 `index.json` 中的增量 ID 后，可将其赋给 `$Id` 并执行以下命令。

```powershell
$Store = Join-Path $Lab '.system_generated\automatic-backup-v4\incremental'
$Recovered = Join-Path $Output 'reconstructed.zip'
& $Cli backup-materialize $Store $Id $Recovered
if ($LASTEXITCODE) { throw '恢复点重建失败' }
& $Cli verify-backup $Recovered
```

手工检查点使用 `backup-checkpoint <已有的私有增量目录> <完整ZIP绝对路径>`。该命令返回 `checkpoint_id`。手工检查点和独立归档由使用者保管，不参与自动轮转。没有经过实际验证的恢复副本前，请保留原库、增量目录、手工备份和独立保存的草稿等资料。

使用合成库执行上面的命令，并按[原生验证索引](../../validation/README.md)验证当前版本。历史 Python CLI 与比较驱动仅在单独固定工作树 `9ffe3ee54430db0b7055ddc6a61da27410180cff` 复验，不能从当前 `main` 执行或作为运行依赖。历史报告的隔离 PATH 和 PE 检查不等同于在干净 Windows 或 macOS 实机上验收；旧库只做经明确批准的独立副本迁移，不接管原目录。

### 原生 MCP（只读候选）

Windows 使用同一个桌面 `MathBank.exe`，不用下载另一个程序。把它的绝对路径填入本机 MCP 客户端的 stdio 命令，参数分别为 `mcp` 和你选定的**已登记隔离题库的绝对路径**。不要使用 shell 命令串。以 Claude Desktop 的 JSON 格式为例，路径须替换为实际值：

```json
{"mcpServers":{"mathbank":{"command":"C:\\MathBank\\portable\\MathBank.exe","args":["mcp","D:\\MathBank-Lab"]}}}
```

也可以在 PowerShell 运行 `& 'C:\MathBank\portable\MathBank.exe' mcp-config 'D:\MathBank-Lab' codex | Out-Host`，打印绑定当前 EXE 和所选题库的配置。最后一个参数可选 `codex`、`claude-code`、`claude-desktop` 或 `workbuddy`。把输出中 MathBank 的单条配置合并到自己选定的客户端，不要用它覆盖整个配置。该命令不启动客户端或服务、不读取现有客户端配置，也不写任何文件。两条 MCP 命令均拒绝没有原生题库标记的普通目录。若需新的测试库，请先用桌面的 `--new-library` 指定一个尚不存在的绝对目录；不要手工添加标记。已有独立 CLI 的用户仍可继续使用它的 `mcp` 和 `mcp-config` 命令。

服务不监听网络，不调用模型，不创建或迁移题库。使用远程模型的客户端可能把工具结果发给其服务商，请先确认你允许分享的题文和配图范围。先通过 `tools/list` 查看当前工具，`prompts/list` 查看五个上游模板。五个模板是文本，不代表其中提到的每项操作都已实现。

当前候选公开 13 个只读工具：题量和目录、知识点检索、筛题、题目详情、角色限定的位图、同组变式、统计、抽样、分组配额选题、共享选题篮、已保存试卷检索与详情、导入教材目录。参数以本机 `inputSchema` 为准，未支持的筛选项会报错而非静默忽略。未提供助手写入、校订确认、暂存选题、正式导入/导出、材料读取、矢量图或自动写入客户端配置；不是上游 22 工具的完整替代。学生视图仅返回题干与基础信息。此阶段串行响应，不支持中途取消正在执行的调用。

桌面「智能组卷 → 助手复核」可在系统确认后分享当前选题篮。把编号交给可信的本机 MCP 客户端；`get_shared_cart` 只按编号读取，没有列出全部分享的 MCP 接口。题文、分值、来源与考点包含在分享中，答案和评析不在内。编号 24 小时内有效，撤回、切库、题目变化或到期后不能再读取；撤回不能收回助手先前读取的数据。
