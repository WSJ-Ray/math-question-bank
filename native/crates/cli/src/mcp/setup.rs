//! Generate text for an explicitly selected client. Never modify its profile.
use mathbank_core::{paths::Project, Error};
use serde_json::{json, Value};
use std::{ffi::OsStr, path::Path};

fn address(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .filter(|s| path.is_absolute() && !s.chars().any(char::is_control))
        .ok_or(Error::Config)
}

fn config(client: &OsStr, exe: &Path, root: &Path) -> Result<String, Error> {
    let command = address(exe)?;
    let args = ["mcp", address(root)?];
    let encode = |data: &Value| serde_json::to_string(data).map_err(|_| Error::Config);
    let entry = match client.to_str() {
        Some("codex") => {
            // With control characters excluded, JSON strings and arrays here
            // are also valid TOML; all Windows separators remain escaped.
            return Ok(format!(
                "[mcp_servers.mathbank]\ncommand = {}\nargs = {}",
                encode(&json!(command))?,
                encode(&json!(args))?
            ));
        }
        Some("claude-desktop") => json!({"command":command,"args":args}),
        Some("claude-code" | "workbuddy") => {
            json!({"type":"stdio","command":command,"args":args})
        }
        _ => return Err(Error::Config),
    };
    serde_json::to_string_pretty(&json!({"mcpServers":{"mathbank":entry}}))
        .map_err(|_| Error::Config)
}

/// Render a manual client configuration without writing files, launching a
/// client or taking the library's writer lock. CLI and desktop share this path.
pub fn client_config(root: &Project, client: &OsStr) -> Result<String, Error> {
    mathbank_storage::native_library::verify(root).map_err(|_| Error::InvalidRoot)?;
    config(client, &std::env::current_exe()?, root.root())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn configuration_is_only_one_bound_stdio_command() {
        #[cfg(windows)]
        let (exe, bank) = ("C:\\Program Files\\MathBank\\mathbank.exe", "D:\\试用 库");
        #[cfg(not(windows))]
        let (exe, bank) = ("/Applications/Test MathBank/mathbank", "/tmp/试用 库");

        for client in ["workbuddy", "claude-code", "claude-desktop"] {
            let text = config(OsStr::new(client), Path::new(exe), Path::new(bank)).unwrap();
            let value: Value = serde_json::from_str(&text).unwrap();
            let server = &value["mcpServers"]["mathbank"];
            assert_eq!(server["command"], exe);
            assert_eq!(server["args"], json!(["mcp", bank]));
            assert_eq!(server.get("type").is_none(), client == "claude-desktop");
        }
        let text = config(OsStr::new("codex"), Path::new(exe), Path::new(bank)).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(lines[0], "[mcp_servers.mathbank]");
        assert_eq!(
            serde_json::from_str::<String>(lines[1].strip_prefix("command = ").unwrap()).unwrap(),
            exe
        );
        let args: Value = serde_json::from_str(lines[2].strip_prefix("args = ").unwrap()).unwrap();
        assert_eq!(args, json!(["mcp", bank]));
        assert!(config(OsStr::new("unknown"), Path::new(exe), Path::new(bank)).is_err());
        assert!(config(OsStr::new("codex"), Path::new("relative"), Path::new(bank)).is_err());
        let malformed = PathBuf::from(format!("{bank}\nforbidden"));
        assert!(config(OsStr::new("codex"), Path::new(exe), &malformed).is_err());
    }
}
