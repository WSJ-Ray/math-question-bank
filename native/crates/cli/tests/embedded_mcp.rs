use mathbank_storage::native_library;
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const CLI: &str = env!("CARGO_BIN_EXE_mathbank");

#[test]
fn stdio_open_refusals_have_no_stdout_and_make_no_library() {
    let tmp = tempfile::tempdir().unwrap();
    let plain = tmp.path().join("unregistered");
    fs::create_dir(&plain).unwrap();
    let marker = plain.join("keep.txt");
    fs::write(&marker, "keep").unwrap();
    let bank = native_library::create(&tmp.path().join("library")).unwrap();
    for args in [
        vec![OsStr::new("mcp")],
        vec![OsStr::new("mcp"), plain.as_os_str()],
        vec![
            OsStr::new("mcp"),
            bank.root().as_os_str(),
            OsStr::new("extra"),
        ],
        vec![
            OsStr::new("mcp-config"),
            bank.root().as_os_str(),
            OsStr::new("unknown"),
        ],
        vec![OsStr::new("mcp"), OsStr::new("library")],
    ] {
        let out = Command::new(CLI)
            .current_dir(tmp.path())
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }
    assert_eq!(fs::read_dir(plain).unwrap().count(), 1);
    assert_eq!(fs::read(marker).unwrap(), b"keep");
    assert!(!bank.database().exists());
}

#[test]
fn current_executable_and_real_stdio_use_the_same_registered_library() {
    let tmp = tempfile::tempdir().unwrap();
    let bank = native_library::create(&tmp.path().join("小 题库")).unwrap();
    let config = Command::new(CLI)
        .arg("mcp-config")
        .arg(bank.root())
        .arg("claude-desktop")
        .output()
        .unwrap();
    assert!(config.status.success());
    assert!(config.stderr.is_empty());
    let json: Value = serde_json::from_slice(&config.stdout).unwrap();
    let entry = &json["mcpServers"]["mathbank"];
    let bin = Path::new(entry["command"].as_str().unwrap());
    assert_eq!(
        fs::canonicalize(bin).unwrap(),
        fs::canonicalize(CLI).unwrap()
    );
    let args = entry["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap());
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        writeln!(input, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-11-25"}}}}"#).unwrap();
        writeln!(
            input,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        writeln!(input, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let frames: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["result"]["protocolVersion"], "2025-11-25");
    assert!(frames[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "get_shared_cart"));
    assert!(!bank.database().exists());
}
