use super::{json_reply, transport::Response, REPO, VERSION};
use reqwest::{blocking::Client, header::ACCEPT, redirect::Policy, StatusCode};
use semver::Version;
use serde::Deserialize;
use serde_json::json;
use std::{io::Read, time::Duration};

const RESPONSE_LIMIT: u64 = 512 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    name: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
}

pub(super) fn repository_url() -> String {
    format!("https://github.com/{REPO}")
}

pub(super) fn releases_url() -> String {
    format!("{}/releases", repository_url())
}

fn stable_version(tag: &str) -> Option<Version> {
    if tag.len() > 128 {
        return None;
    }
    let version = Version::parse(tag.strip_prefix(['v', 'V']).unwrap_or(tag)).ok()?;
    version.pre.is_empty().then_some(version)
}

pub fn is_project_link(url: &str) -> bool {
    let releases = releases_url();
    url == repository_url()
        || url == releases
        || url
            .strip_prefix(&format!("{releases}/tag/"))
            .is_some_and(|tag| stable_version(tag).is_some())
}

fn error(message: &str) -> Response {
    json_reply(
        502,
        json!({"status":"error", "current_version":VERSION, "message":message}),
    )
}

pub(super) fn check() -> Response {
    let response = Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(Policy::none())
        .user_agent(format!("MathBank/{VERSION}"))
        .build()
        .and_then(|client| {
            client
                .get(format!(
                    "https://api.github.com/repos/{REPO}/releases/latest"
                ))
                .header(ACCEPT, "application/vnd.github+json")
                .send()
        });
    let Ok(response) = response else {
        return error("连接 GitHub 检查更新失败，请稍后重试。");
    };
    match response.status() {
        StatusCode::NOT_FOUND => json_reply(
            200,
            json!({"status":"success", "current_version":VERSION, "has_update":false,
                "latest_version":null, "release_url":releases_url(), "message":"暂未发布正式版本。"}),
        ),
        StatusCode::OK => {
            let mut bytes = Vec::new();
            if response
                .take(RESPONSE_LIMIT + 1)
                .read_to_end(&mut bytes)
                .is_err()
                || bytes.len() as u64 > RESPONSE_LIMIT
            {
                return error("未能读取 GitHub 发布信息。");
            }
            release_details(&bytes)
        }
        _ => error("GitHub 暂时无法提供发布信息，请稍后重试。"),
    }
}

fn release_details(bytes: &[u8]) -> Response {
    let Ok(release) = serde_json::from_slice::<Release>(bytes) else {
        return error("GitHub 发布信息格式无效。");
    };
    let Some(latest) = stable_version(&release.tag_name) else {
        return error("GitHub 正式发布的版本标签无效。");
    };
    if release.draft || release.prerelease {
        return error("GitHub 返回了非正式版本。");
    }
    let current = Version::parse(VERSION).expect("VERSION must be a semantic version");
    json_reply(
        200,
        json!({"status":"success", "current_version":VERSION,
            "has_update":latest.cmp_precedence(&current).is_gt(),
            "latest_version":format!("v{latest}"),
            "release_url":format!("{}/tag/{}", releases_url(), release.tag_name),
            "release_title":release.name, "release_body":release.body,
            "published_at":release.published_at}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_and_builds_the_link_from_the_configured_repo() {
        for (tag, newer) in [
            ("v3.11.0", true),
            ("v3.1.1+build.2", false),
            ("3.0.9", false),
        ] {
            let fixture = json!({"tag_name":tag, "draft":false, "prerelease":false,
                "html_url":"https://example.invalid/untrusted", "body":"<b>Release notes</b>"});
            let response = release_details(fixture.to_string().as_bytes());
            assert_eq!(response.status, 200);
            let data = serde_json::from_slice::<serde_json::Value>(&response.body).unwrap();
            assert_eq!(data["has_update"], newer);
            assert_eq!(data["release_url"], format!("{}/tag/{tag}", releases_url()));
            assert!(is_project_link(data["release_url"].as_str().unwrap()));
        }
    }

    #[test]
    fn rejects_invalid_release_metadata_and_unrelated_links() {
        for fixture in [
            json!({"tag_name":"v4.0.0/extra","draft":false,"prerelease":false}),
            json!({"tag_name":"v4.0.0-alpha","draft":false,"prerelease":true}),
            json!({"tag_name":"v4.0.0","draft":true,"prerelease":false}),
        ] {
            assert_eq!(release_details(fixture.to_string().as_bytes()).status, 502);
        }
        for url in [
            "https://github.com/JudgePeach/math-question-bank/releases",
            "https://github.com/WSJ-Ray/math-question-bank/releases/download/v4.0.0/setup.exe",
            "https://github.com/WSJ-Ray/math-question-bank/releases/tag/v4.0.0?next=other",
        ] {
            assert!(!is_project_link(url));
        }
    }
}
