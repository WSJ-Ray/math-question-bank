#[path = "../src/bridge.rs"]
mod bridge;
#[path = "../src/window.rs"]
mod window;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (root, _) = window::arguments()?;
    let marker = std::fs::read(root.root().join(".desktop-validation"))?;
    let script = if marker == b"upstream-paper-fixture" {
        include_str!("../../validation/upstream_paper_probe.js")
    } else if marker == b"upstream-editor-fixture" {
        include_str!("../../validation/upstream_editor_probe.js")
    } else {
        include_str!("../../validation/desktop_probe.js")
    };
    window::run(bridge::Bridge::start(root)?, Some(script))?;
    Ok(())
}
