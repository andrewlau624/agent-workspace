use super::types::{ApiResponse, GithubApi};
use crate::exec;
use anyhow::{bail, Context, Result};
use std::cell::RefCell;
use std::collections::HashMap;
use std::process::Command;

/// The real API: `gh api -i`, so auth is the user's `gh` login and no token is handled here.
pub struct GhCli;

impl GithubApi for GhCli {
    fn get(&self, path: &str, etag: Option<&str>) -> Result<ApiResponse> {
        let mut cmd = Command::new("gh");
        cmd.args(["api", "-i", path]);
        if let Some(etag) = etag {
            cmd.args(["-H", &format!("If-None-Match: {etag}")]);
        }
        // gh exits 1 on 304 and on HTTP errors but still prints the status line and headers.
        let out = exec::run(&mut cmd, Some(std::time::Duration::from_secs(60)))?;
        parse_response(&out.stdout).with_context(|| format!("gh api {path}: {}", out.stderr.trim()))
    }

    fn graphql(&self, query: &str, vars: &[(&str, String)]) -> Result<serde_json::Value> {
        let mut cmd = Command::new("gh");
        cmd.args(["api", "graphql", "-f", &format!("query={query}")]);
        for (name, value) in vars {
            // -F sends digits as a number, which is what an `Int!` variable needs.
            cmd.args(["-F", &format!("{name}={value}")]);
        }
        let out = exec::run(&mut cmd, Some(std::time::Duration::from_secs(60)))?;
        let body: serde_json::Value = serde_json::from_str(&out.stdout).with_context(|| format!("gh api graphql: {}", out.stderr.trim()))?;
        if let Some(error) = body["errors"][0]["message"].as_str() {
            bail!("GitHub GraphQL: {error}");
        }
        Ok(body["data"].clone())
    }
}

/// Parses `gh api -i` output: status line, headers, blank line, body.
pub fn parse_response(raw: &str) -> Result<ApiResponse> {
    let (head, body) = raw.split_once("\r\n\r\n").or_else(|| raw.split_once("\n\n")).unwrap_or((raw, ""));
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or_default();
    let status = status_line.strip_prefix("HTTP/").and_then(|rest| rest.split_whitespace().nth(1)).and_then(|code| code.parse::<u16>().ok());
    let Some(status) = status else { bail!("no HTTP status line in response") };
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    Ok(ApiResponse { status, etag: headers.remove("etag"), poll_interval: headers.get("x-poll-interval").and_then(|v| v.parse().ok()), body: body.to_owned() })
}

/// In-memory API for tests. Unknown paths answer an empty list; a matching ETag answers 304.
#[derive(Default)]
pub struct FakeGithub {
    routes: RefCell<HashMap<String, (String, Option<u32>)>>,
    /// Every request made: path and the ETag it carried.
    pub calls: RefCell<Vec<(String, Option<String>)>>,
    /// How many GraphQL queries were made.
    pub graphql_calls: RefCell<usize>,
}

impl FakeGithub {
    pub fn set(&self, path: &str, body: serde_json::Value) {
        self.routes.borrow_mut().insert(path.to_owned(), (body.to_string(), None));
    }

    pub fn set_poll_interval(&self, path: &str, seconds: u32) {
        if let Some(route) = self.routes.borrow_mut().get_mut(path) {
            route.1 = Some(seconds);
        }
    }

    /// The GraphQL answer for one pull request (`data.repository.pullRequest`).
    pub fn set_pull_request_graph(&self, repo: &str, number: i64, pull_request: serde_json::Value) {
        self.set(&format!("graphql:{repo}#{number}"), serde_json::json!({ "repository": { "pullRequest": pull_request } }));
    }

    fn etag_of(body: &str) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        body.hash(&mut h);
        format!("\"{:x}\"", h.finish())
    }
}

impl GithubApi for FakeGithub {
    fn get(&self, path: &str, etag: Option<&str>) -> Result<ApiResponse> {
        self.calls.borrow_mut().push((path.to_owned(), etag.map(str::to_owned)));
        let (body, poll_interval) = self.routes.borrow().get(path).cloned().unwrap_or_else(|| {
            // Unset: nothing there. The commit endpoints answer with an object around their list, the others with a list.
            let empty = if path.contains("/check-runs?") { r#"{"total_count":0,"check_runs":[]}"# } else if path.contains("/status?") { r#"{"total_count":0,"statuses":[]}"# } else { "[]" };
            (empty.to_owned(), None)
        });
        let current = Self::etag_of(&body);
        if etag == Some(current.as_str()) {
            return Ok(ApiResponse { status: 304, etag: Some(current), poll_interval, body: String::new() });
        }
        Ok(ApiResponse { status: 200, etag: Some(current), poll_interval, body })
    }

    fn graphql(&self, _query: &str, vars: &[(&str, String)]) -> Result<serde_json::Value> {
        *self.graphql_calls.borrow_mut() += 1;
        let var = |name: &str| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str()).unwrap_or_default();
        let key = format!("graphql:{}/{}#{}", var("owner"), var("name"), var("number"));
        match self.routes.borrow().get(&key) {
            Some((body, _)) => Ok(serde_json::from_str(body)?),
            None => bail!("no GraphQL answer set for {key}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gh_output() {
        let ok = parse_response("HTTP/2.0 200 OK\r\nEtag: W/\"abc\"\r\nX-Poll-Interval: 60\r\n\r\n[{\"a\":1}]").unwrap();
        assert_eq!(ok, ApiResponse { status: 200, etag: Some("W/\"abc\"".into()), poll_interval: Some(60), body: "[{\"a\":1}]".into() });
        let not_modified = parse_response("HTTP/2.0 304 Not Modified\r\nEtag: \"abc\"\r\n\r\n").unwrap();
        assert_eq!((not_modified.status, not_modified.body.as_str()), (304, ""));
        assert!(parse_response("").is_err());
    }
}
