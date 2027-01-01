# MathBank · Local Math Question Bank and Exam Workbench

[中文](README.md) | [English](README_EN.md)

MathBank helps secondary-school math teachers collect, review, classify and find questions on their own computer, then assemble and export exams and answer sheets. Keep original answers, teaching notes, sources, curriculum locations and illustrations with each question.

**Current `main` uses Rust and Tauri. The Python launchers are gone, and the native app does not claim or migrate old libraries automatically.** These are isolated candidates, not a signed release, full cross-platform qualification or a drop-in replacement for every legacy workflow. See [Historical Python material](#historical-python-material) for the old documentation and tools.

<a href="https://raw.githubusercontent.com/WSJ-Ray/math-question-bank/main/.github/media/MathBank-Rust-Performance.mp4"><img src=".github/media/MathBank-Rust-Performance.jpg" width="560" alt="Open the MathBank Rust desktop benchmark and workflow video"></a>

[Rust desktop benchmarks and demo (50 seconds, MP4, in Chinese)](https://raw.githubusercontent.com/WSJ-Ray/math-question-bank/main/.github/media/MathBank-Rust-Performance.mp4)

See how long the Python and Rust versions take to fingerprint 10,000 synthetic questions and find duplicates in a batch of 500. The second half shows how to preview formulas, find questions and build an exam.

## Quick start

### Run an existing native candidate

- **Windows x64:** Put a verified candidate in a separate new folder and open `portable/MathBank.exe`. Windows needs system WebView2; the app does not install system components. With no arguments, it only uses `MathBank-data` next to the executable. It creates that directory if absent and does not search for old libraries.
- **macOS:** If you have built and checked `MathBank.app` for your Mac architecture, open it in Finder in an approved test environment. With no arguments, it uses `~/Library/Application Support/local.mathbank.desktop-p10`. Apple Silicon and Intel builds are separate. Do not bypass signing or Gatekeeper checks, and do not take a build path as proof of a release or real-device qualification.

For a first check, choose an **absolute path that does not yet exist**. Later, use `--library` to reopen the same registered test library. Close the previous instance first; do not share a library with another writer.

```powershell
# Windows: replace the example path with your verified executable
$Exe = 'C:\MathBank-Candidate\portable\MathBank.exe'
$Lab = Join-Path $env:TEMP ('MathBank-Lab-' + [guid]::NewGuid().ToString('N'))
& $Exe --new-library $Lab
# After closing that window:
& $Exe --library $Lab
```

```sh
# macOS: replace the example path with your verified .app
APP="/absolute/path/to/MathBank.app"
LAB="$HOME/MathBank-Lab-$(date +%Y%m%d%H%M%S)"
"$APP/Contents/MacOS/MathBank" --new-library "$LAB"
# After closing that window:
"$APP/Contents/MacOS/MathBank" --library "$LAB"
```

Do not point `--library` at a production library, overwrite the old installation, or add markers by hand. If the window does not open, check the path, architecture and system WebView. Use `--check` with an isolated path to see startup checks without opening a window. Do not switch to a historical launcher for the same library.

### Connect a local assistant to a library (Windows)

Use the same `MathBank.exe` for both modes. Double-click it to open the desktop. An MCP client starts it with `mcp` to communicate over standard input and output, without opening a window or listening on a port. Use the registered library from the example above; no separate CLI is required.

In PowerShell, print the entry for your client:

```powershell
& $Exe mcp-config $Lab codex | Out-Host
```

Add only the MathBank entry to the client; do not replace its existing configuration. The generator prints instructions without changing client settings. For manual setup, set the command to the absolute path of the EXE. Pass two separate arguments: `mcp` and the absolute path of the registered library. Other supported configuration formats are `claude-code`, `claude-desktop` and `workbuddy`.

You can also open **System Settings → MCP Settings** in the desktop app and copy the generated entry into your client manually; MathBank does not change your client settings.

MCP exposes 13 read-only tools and 5 prompt templates. It cannot write to the library on the assistant’s behalf. Tool results can include question text and permitted illustrations; a client that uses a cloud model may send those results to its provider. See the [native MCP configuration and permissions](native/crates/cli/README.md#原生-mcp只读候选).

### Build from current source

Run from the repository root. Prepare a native Rust toolchain and the platform's build dependencies (MSVC/SDK on Windows, Xcode tools on macOS). The desktop uses system WebView2 or WebKit. Python and pip are not needed. Node.js is only for packaging and some development checks, not the desktop runtime.

```text
cargo build --locked --release --manifest-path native/Cargo.toml -p mathbank-desktop --bin mathbank-desktop -p mathbank-cli --bin mathbank
```

On Windows, run `native\target\release\mathbank-desktop.exe`; on macOS, use `native/target/release/mathbank-desktop`. Use the explicit isolated-library options above rather than turning a build folder into a production library. For a separate candidate with a manifest, start from a clean source tree on the target platform:

```text
node native/packaging/candidate.mjs build --target x86_64-pc-windows-msvc
node native/packaging/candidate.mjs verify "<independent output candidate directory>"
```

On the corresponding Mac, use `aarch64-apple-darwin` (Apple Silicon) or `x86_64-apple-darwin` (Intel). See [Candidate packaging](native/packaging/README.md) and [Platform qualification](native/validation/p11_platform_gate.md) for output, manifests and validation boundaries. Manifest verification is not signature or runtime verification.

For a local installer, use a clean checkout with the offline dependencies prepared. On Windows x64, run `node native/packaging/installer.mjs windows` with Inno Setup 6 installed. On a Mac, run `node native/packaging/installer.mjs dmg` to build for the host CPU. Both commands create a new directory under `Release_Output`. These unsigned builds are for local validation only.

## Everyday work

Use **Settings → About → Check for updates** to check [WSJ-Ray’s GitHub Releases](https://github.com/WSJ-Ray/math-question-bank/releases) for a stable version. Open the release page to read the notes and choose the package for your platform. The check reads release metadata, and installation is manual.

New profiles default to Ocean Blue. Existing color and light or dark preferences stay in place. The home entry opens the question bank without clearing existing filters.

Question-bank and exam selection searches match all words across fields, including the question, answer, teacher notes and source. Search Chinese text or formulas directly. Use `#number` to look up the exact displayed question number. Searches use the current library while the temporary index catches up with edits.

1. In **Question bank**, add a question and check its math, pictures, source and curriculum location. Display numbers follow the current order. Relations, saved exams and Agent reads use stable IDs. If someone has changed the question since you opened it, the editor keeps your input. Save a draft before reopening the current question to compare. New linked drafts carry the same revision check. Check any differences in answers or figures shown during duplicate review.
2. In **Import**, prepare review materials from supported Markdown, TeX and Word files. Word review covers text, formulas and images where their source and association can be checked. When that evidence is insufficient, keep the source or preview for review. Processing a queue does not insert questions; only explicit import does. A missing response is checked by its existing request ID, not resent automatically.
3. In **Exam builder**, choose questions, adjust layout and points, then use **插入分页** to start the next question on a new page after the current answer space. **取消分页** restores automatic layout. Saved exams, A4 print, PDF, Word and TeX preserve breaks for student papers and teacher copies with questions. Answers-only output and A3 answer sheets paginate independently. Verify actual PDF and DOCX output independently. PDF generally needs local XeLaTeX; editable Word formulas generally need local Pandoc. Missing components are reported rather than installed by the app.
4. In **Settings → Library sharing**, select, preview and import questions. Share ZIPs omit saved exams and other library state. Importing the same package again needs separate confirmation. Check sources, images and permissions before sharing. Share imports and automatic backups reuse the first verified recovery point for the library that local day. It may predate the first import. Make a separate full backup to preserve work between batches. Pictures flagged as missing in the receipt will also be missing after recovery.

Solving, single-image OCR, manual TikZ drawing, text classification and exam export use the native engine by default. The exam builder selects questions locally. For model review, choose **模型复核** under **选题方式**. Only after confirmation does the app send the selection criteria and candidate text to the configured model. Charges may apply. Cancelling sends nothing and adds no questions.

The base portable candidate does not bundle MuPDF or Poppler. Retaining a PDF source, reading previously verified historical material and splitting a PDF into questions are different operations. Optional local tools only enable their stated subset; not all scanned pages, old jobs or formulas can be recovered. The local OCR image review displays and checks the image without recognizing text or redrawing it. Use model-assisted operations only through a supported, configured entry; unknown results are not resent. See [Scope and evidence](native/validation/p10_status.md).

## Optional local web server, CLI and backups

The desktop does not launch a web server. Axum is optional and listens only on loopback. To use the CLI built above, close the desktop before serving the same test library. These Windows examples reuse `$Lab`:

```powershell
$Cli = '.\native\target\release\mathbank.exe'
& $Cli search $Lab -q 'functions' -n 3 --format json
& $Cli serve $Lab --port 8000
# Open http://127.0.0.1:8000/ on the same computer. Search does not need the server.
```

On macOS, use `native/target/release/mathbank`. The read-only Agent API can supply candidate questions, their original text and available illustrations to preparation tools. Do not expose the test service to the public Internet. See the [Native CLI](native/crates/cli/README.md) for query options.

- Keep the original application, library, browser profile and an independent backup. Do not unpack over the old installation or open its directory with the native app. See the [Upgrade notice](覆盖升级说明.txt).
- The CLI provides `backup <absolute test-library path> <absolute new ZIP path>` and `verify-backup <ZIP path>`. Check the ZIP before restoring to a separate copy. `restore-copy <absolute separate container path> <absolute ZIP path>` produces a recovery subdirectory, not automatic native registration or cutover.
- In current source builds, the desktop app and an explicitly started `serve` process check for a daily backup after about a minute. Under **Settings → Library sharing → Import**, select **刷新备份状态** to see the last check. Failures are retried after a delay. Checks stop on exit. Read-only Agent, MCP and `--check` sessions do not start backups. With the library closed, `backup-tick <absolute test-library path>` runs one check and rotates automatic backups.
- The library stores automatic backups in `.system_generated/automatic-backup-v4/`. It keeps the last seven local calendar days and up to three weekly points, normally for up to 30 days. A weekly ZIP preserves the original time of a complete daily point at least seven days old. The last standalone ZIP stays until a replacement is verified. Rotation removes only registered expired automatic backups and their unreferenced blocks. Keep independent manual backups separately.
- New incremental checkpoints reuse SQLite pages and unchanged figures. Keep the whole incremental directory together. Use the incremental ID in the import receipt or `index.json` with `backup-materialize <absolute incremental directory> <ID> <absolute new ZIP path>`, then check the ZIP with `verify-backup`. The current reader accepts older checkpoints. Before rolling back, materialize and verify the required ZIPs and keep them separately. Do not rotate a newer index with an older app.
- A library backup is not a complete working environment. Keep configuration, secrets, browser drafts and selected questions, original documents, legacy project drafts and external asset directories separately. Never put secrets in share archives or commit them. Before rolling back, preserve any data added by the newer app. The [synthetic copy and rollback rehearsal](native/validation/p11_copy_rehearsal.md) is not authorization to migrate real data.

## Historical Python material

The old Python/FastAPI launchers, dependency instructions, tutorials and tests do not run in current `main`. For historical reproduction, create a separate worktree **without production library data**:

```text
git worktree add --detach ../mathbank-python-history 9ffe3ee54430db0b7055ddc6a61da27410180cff
```

Read the historical README and run historical commands only in that directory. Do not copy the Python runtime, lockfiles, scripts or tests back into current `main`. Some reports separately pin the P0 comparison revision or other evidence commits; those references do not add a Python dependency to the current app. See [Current and historical validation entry points](native/validation/README.md).

[GNU AGPLv3 license](LICENSE).
