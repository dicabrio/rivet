//! GitHub: pull requests and the person's own projects. Public projects need no account.

use crate::git::Res;
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub user: String,
    pub state: String,
    pub draft: bool,
    pub created: i64,
    pub updated: i64,
    pub body: String,
    pub head: String,
    pub base: String,
    pub url: String,
    pub commits: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Talk {
    pub user: String,
    pub time: i64,
    pub body: String,
}

#[derive(Clone, Debug, Default)]
pub struct Project {
    pub name: String,
    pub about: String,
    pub url: String,
    pub private: bool,
}

fn time(v: &Value) -> i64 {
    v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp()).unwrap_or(0)
}

fn st(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

pub fn parse_pull(v: &Value) -> Pull {
    let merged = !v["merged_at"].is_null();
    Pull {
        number: v["number"].as_u64().unwrap_or(0),
        title: st(&v["title"]),
        user: st(&v["user"]["login"]),
        state: if merged { "merged".into() } else { st(&v["state"]) },
        draft: v["draft"].as_bool().unwrap_or(false),
        created: time(&v["created_at"]),
        updated: time(&v["updated_at"]),
        body: st(&v["body"]),
        head: st(&v["head"]["label"]),
        base: st(&v["base"]["ref"]),
        url: st(&v["html_url"]),
        commits: v["commits"].as_u64().unwrap_or(0),
    }
}

fn call(method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Res<Value> {
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(20)).redirects(0).build();
    let mut r = agent
        .request(method, &format!("https://api.github.com{path}"))
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "git-client");
    if let Some(t) = token {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    let res = match body {
        Some(b) => r.set("Content-Type", "application/json").send_string(&b.to_string()),
        None => r.call(),
    };
    match res {
        Ok(r) => {
            let s = r.into_string().map_err(|e| e.to_string())?;
            serde_json::from_str(&s).map_err(|_| "GitHub sent an answer Rivet can't read.".into())
        }
        Err(ureq::Error::Status(code, r)) => {
            let v: Value = r.into_string().ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
            Err(match code {
                401 => "GitHub doesn't accept the saved access token. Add a new one under Services.".into(),
                403 | 429 => "GitHub refused this for now. Without an account it only answers a limited number of questions per hour; connecting one under Services lifts that.".into(),
                404 => "GitHub can't find this project. If it's private, connect your account under Services.".into(),
                _ => {
                    let why = v["errors"][0]["message"].as_str().or(v["message"].as_str()).unwrap_or("no reason given");
                    format!("GitHub said no ({code}): {why}")
                }
            })
        }
        Err(_) => Err("GitHub can't be reached. Check the internet connection.".into()),
    }
}

pub fn pulls(slug: &(String, String), state: &str, token: Option<&str>) -> Res<Vec<Pull>> {
    let v = call("GET", &format!("/repos/{}/{}/pulls?state={state}&per_page=50&sort=updated&direction=desc", slug.0, slug.1), token, None)?;
    Ok(v.as_array().map(|a| a.iter().map(parse_pull).collect()).unwrap_or_default())
}

pub fn pull(slug: &(String, String), n: u64, token: Option<&str>) -> Res<(Pull, Vec<Talk>)> {
    let p = parse_pull(&call("GET", &format!("/repos/{}/{}/pulls/{n}", slug.0, slug.1), token, None)?);
    let c = call("GET", &format!("/repos/{}/{}/issues/{n}/comments?per_page=50", slug.0, slug.1), token, None)?;
    let talk = c
        .as_array()
        .map(|a| a.iter().map(|v| Talk { user: st(&v["user"]["login"]), time: time(&v["created_at"]), body: st(&v["body"]) }).collect())
        .unwrap_or_default();
    Ok((p, talk))
}

pub fn create(slug: &(String, String), title: &str, body: &str, head: &str, base: &str, draft: bool, token: &str) -> Res<Pull> {
    let b = json!({"title": title, "body": body, "head": head, "base": base, "draft": draft});
    Ok(parse_pull(&call("POST", &format!("/repos/{}/{}/pulls", slug.0, slug.1), Some(token), Some(b))?))
}

pub fn merge(slug: &(String, String), n: u64, how: &str, token: &str) -> Res<()> {
    call("PUT", &format!("/repos/{}/{}/pulls/{n}/merge", slug.0, slug.1), Some(token), Some(json!({"merge_method": how}))).map(|_| ())
}

pub fn projects(token: &str) -> Res<Vec<Project>> {
    let v = call("GET", "/user/repos?per_page=100&sort=pushed", Some(token), None)?;
    Ok(v.as_array()
        .map(|a| {
            a.iter()
                .map(|v| Project {
                    name: st(&v["full_name"]),
                    about: st(&v["description"]),
                    url: st(&v["clone_url"]),
                    private: v["private"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Where a new Rivet can be downloaded.
pub const DOWNLOAD: &str = "https://github.com/dicabrio/rivet/releases/latest";

/// The version of the latest release, when that is newer than this Rivet. Drafts and pre-releases don't count.
pub fn new_version() -> Res<Option<String>> {
    let v = call("GET", "/repos/dicabrio/rivet/releases/latest", None, None)?;
    Ok(newer(&st(&v["tag_name"]), env!("CARGO_PKG_VERSION")))
}

fn newer(tag: &str, own: &str) -> Option<String> {
    let v = tag.trim_start_matches('v');
    let parts = |s: &str| s.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u32>>>();
    (parts(v)? > parts(own)?).then(|| v.to_string())
}

// The access token lives in the Mac's own keychain, never in Rivet's files.

const ITEM: &str = "Rivet GitHub access";

pub fn load_token() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let o = Command::new("/usr/bin/security").args(["find-generic-password", "-s", ITEM, "-a", "github", "-w"]).stdin(Stdio::null()).output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !t.is_empty()).then_some(t)
}

pub fn save_token(token: &str) -> Res<()> {
    if !cfg!(target_os = "macos") {
        return Err("Saving an account only works on a Mac for now.".into());
    }
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err("That doesn't look like a GitHub access token.".into());
    }
    // Sent through the input, so the token never shows up in the list of running programs.
    let mut c = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let line = format!("add-generic-password -U -s \"{ITEM}\" -a github -w {token}\n");
    c.stdin.take().unwrap().write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let _ = c.wait();
    if load_token().as_deref() == Some(token) {
        Ok(())
    } else {
        Err("The keychain didn't keep the token.".into())
    }
}

pub fn forget_token() {
    let _ = Command::new("/usr/bin/security")
        .args(["delete-generic-password", "-s", ITEM, "-a", "github"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_newer_version() {
        assert_eq!(newer("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(newer("v0.10.0", "0.9.1").as_deref(), Some("0.10.0"));
        for old in ["v0.1.0", "v0.0.9", "nightly", ""] {
            assert_eq!(newer(old, "0.1.0"), None, "{old}");
        }
    }

    #[test]
    fn reads_a_pull_request() {
        let v = json!({"number": 7, "title": "T", "user": {"login": "kim"}, "state": "closed", "merged_at": "2025-10-01T10:00:00Z",
            "created_at": "2025-10-01T09:00:00Z", "head": {"label": "kim:x"}, "base": {"ref": "main"}, "body": null, "commits": 3});
        let p = parse_pull(&v);
        assert_eq!((p.number, p.state.as_str(), p.head.as_str(), p.base.as_str(), p.commits), (7, "merged", "kim:x", "main", 3));
        assert!(p.created > 0 && p.body.is_empty());
    }
}
