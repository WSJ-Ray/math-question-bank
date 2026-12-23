#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod window;

fn main() -> std::process::ExitCode {
    // A subprocess launched by an MCP client must not initialize Tauri, open
    // the default library, take a writer lock, or show an error dialog.
    let mut args = std::env::args_os().skip(1).peekable();
    if let Some(command) = args.peek() {
        if command == "mcp" || command == "mcp-config" {
            #[cfg(all(windows, not(debug_assertions)))]
            if command == "mcp-config" {
                attach_config_console_if_detached();
            }
            return mathbank_cli::run_embedded_mcp(args);
        }
    }
    if let Err(error) = launch() {
        eprintln!("MathBank desktop: {error}");
        #[cfg(all(windows, not(debug_assertions)))]
        if !std::env::args_os().any(|a| a == "--check") {
            rfd::MessageDialog::new()
                .set_title("MathBank")
                .set_description(error.to_string())
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

// A GUI-subsystem executable may get *no* handles when launched interactively
// from cmd.exe. For the human-readable configuration printer only, reuse the
// parent's console in that case. Never replace inherited MCP or pipeline I/O.
#[cfg(all(windows, not(debug_assertions)))]
fn attach_config_console_if_detached() {
    use std::os::windows::io::AsRawHandle;

    let handles = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    if handles.iter().all(|&h| h.is_null() || h as isize == -1) {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
        }
        // SAFETY: ATTACH_PARENT_PROCESS is a documented scalar sentinel. No
        // pointers or ownership transfers are involved; no new console opens.
        unsafe { AttachConsole(u32::MAX) };
    }
}

fn launch() -> Result<(), Box<dyn std::error::Error>> {
    window::startup_stage("entered Rust entry point");
    let (root, check) = window::arguments()?;
    window::startup_stage("isolated library path resolved");
    let bridge = bridge::Bridge::start(root)?;
    window::startup_stage("native library opened");
    if check {
        #[cfg(windows)]
        if window::startup_trace_enabled() {
            // This is the same Tauri/Wry loader used by the application, not
            // the Edge browser version or a registry-value inference.
            eprintln!(
                "MathBank startup: WebView2 loader: {:?}",
                tauri::webview_version()
            );
        }
        let value = bridge.runtime.health();
        println!(
            "{}",
            serde_json::json!({"health":value,"version":bridge.runtime.version()})
        );
        if value["ready"] != true {
            return Err("题库未就绪".into());
        }
        return Ok(());
    }
    window::startup_stage("starting desktop event loop");
    window::run(bridge, None)?;
    Ok(())
}
