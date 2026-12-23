// Test-only WebView2 probe. Cargo never packages this entry as MathBank.
#[path = "../src/bridge.rs"]
mod bridge;
#[path = "../src/window.rs"]
mod window;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 2 || args[0] != "--library" {
        return Err("only an explicit validation library is accepted".into());
    }
    let (root, _) = window::arguments()?;
    if std::fs::read(root.root().join(".desktop-validation"))? != b"mcp-settings-fixture" {
        return Err("not the MCP settings fixture".into());
    }
    let values = serde_json::json!({
        "exe": std::env::current_exe()?,
        "bank": root.root()
    });
    let script = format!(
        "window.mathbankSettingsFixture={values};\n{}",
        include_str!("../../validation/mcp_settings_probe.js")
    );
    window::run(
        bridge::Bridge::start(root)?,
        Some(Box::leak(script.into_boxed_str())),
    )?;
    Ok(())
}
