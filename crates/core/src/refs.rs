//! What a URL points at: the one parser for GitHub pull requests and issues, Linear issues and
//! other web pages. Every crate reads links through `parse`; nothing else matches URL shapes.
//! The TypeScript twin is `app/src/lib/refs.ts`.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Ref {
    /// `repo` is `owner/name`.
    GithubPr { repo: String, number: i64 },
    GithubIssue { repo: String, number: i64 },
    /// `identifier` is the issue's `ENG-123`, upper case.
    Linear { workspace: String, identifier: String },
    /// Any other http(s) URL, kept as given (trimmed).
    Web { url: String },
}

impl Ref {
    /// The one form the URL is stored and compared in: no title slug, query or fragment.
    pub fn url(&self) -> String {
        match self {
            Ref::GithubPr { repo, number } => format!("https://github.com/{repo}/pull/{number}"),
            Ref::GithubIssue { repo, number } => format!("https://github.com/{repo}/issues/{number}"),
            Ref::Linear { workspace, identifier } => format!("https://linear.app/{workspace}/issue/{identifier}"),
            Ref::Web { url } => url.clone(),
        }
    }
}

/// `None` for text that is not an http(s) URL.
pub fn parse(url: &str) -> Option<Ref> {
    let url = url.trim();
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() {
        return None;
    }
    let parts: Vec<&str> = path.split(['/', '?', '#']).collect();
    let known = match host {
        "github.com" => github(&parts),
        "linear.app" => linear(&parts),
        _ => None,
    };
    Some(known.unwrap_or_else(|| Ref::Web { url: url.to_owned() }))
}

/// `owner/name` of a git remote on github.com, in the shapes `git remote get-url` gives: `https://github.com/o/n(.git)`,
/// `ssh://git@github.com/o/n.git` and the scp form `git@github.com:o/n.git`. `None` for another host or shape (the host
/// is compared whole, not searched for in the text).
pub fn github_remote(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let host_of = |authority: &str| authority.rsplit('@').next().and_then(|h| h.split(':').next()).map(str::to_owned);
    let (host, path) = match remote.split_once("://") {
        Some(("https" | "http" | "ssh" | "git", rest)) => rest.split_once('/')?,
        Some(_) => return None,
        None => remote.split_once(':')?,
    };
    if host_of(host).as_deref() != Some("github.com") {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/')).then(|| format!("{owner}/{name}"))
}

fn github(parts: &[&str]) -> Option<Ref> {
    let [owner, name, what, number, ..] = parts else { return None };
    if owner.is_empty() || name.is_empty() {
        return None;
    }
    let (repo, number) = (format!("{owner}/{name}"), number.parse::<i64>().ok().filter(|n| *n > 0)?);
    match *what {
        "pull" => Some(Ref::GithubPr { repo, number }),
        "issues" => Some(Ref::GithubIssue { repo, number }),
        _ => None,
    }
}

fn linear(parts: &[&str]) -> Option<Ref> {
    let [workspace, "issue", id, ..] = parts else { return None };
    let identifier = id.to_ascii_uppercase();
    (!workspace.is_empty() && is_linear_identifier(&identifier)).then(|| Ref::Linear { workspace: (*workspace).to_owned(), identifier })
}

/// `ENG-123`: a team key (a capital letter, then capitals or digits) and a number.
pub fn is_linear_identifier(text: &str) -> bool {
    let Some((team, number)) = text.split_once('-') else { return false };
    (2..=10).contains(&team.len()) && team.starts_with(|c: char| c.is_ascii_uppercase()) && team.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) && !number.is_empty() && number.len() <= 7 && number.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_remote_is_read_by_host_in_every_shape_git_prints() {
        for remote in ["git@github.com:o/n.git", "https://github.com/o/n", "https://github.com/o/n.git", "https://github.com/o/n/", "ssh://git@github.com/o/n.git", "ssh://git@github.com:22/o/n.git", "https://user:token@github.com/o/n.git", " git@github.com:o/n.git\n"] {
            assert_eq!(github_remote(remote).as_deref(), Some("o/n"), "{remote}");
        }
        // Another host that merely mentions github.com, or something that is not a GitHub repository remote.
        for remote in ["/tmp/x", "https://gitlab.com/o/github.com", "https://notgithub.com/o/n", "https://github.com.evil.example/o/n", "git@gitlab.com:o/github.com.git", "https://github.com/o", "https://github.com/o/n/pull/3", "file:///github.com/o/n", "git@github.com:n.git", ""] {
            assert_eq!(github_remote(remote), None, "{remote}");
        }
    }

    fn pr(repo: &str, number: i64) -> Option<Ref> {
        Some(Ref::GithubPr { repo: repo.into(), number })
    }
    fn web(url: &str) -> Option<Ref> {
        Some(Ref::Web { url: url.into() })
    }

    #[test]
    fn urls_parse_to_what_they_point_at() {
        let cases: &[(&str, Option<Ref>)] = &[
            ("https://github.com/acme/web/pull/7", pr("acme/web", 7)),
            ("  http://github.com/acme/web/pull/7/files?w=1#diff  ", pr("acme/web", 7)),
            ("https://github.com/acme/web/pull/7#issuecomment-1", pr("acme/web", 7)),
            ("https://github.com/acme/web/issues/12", Some(Ref::GithubIssue { repo: "acme/web".into(), number: 12 })),
            ("https://linear.app/acme/issue/eng-12/fix-login?x=1", Some(Ref::Linear { workspace: "acme".into(), identifier: "ENG-12".into() })),
            // GitHub and Linear pages that are not a PR or issue are plain web pages.
            ("https://github.com/acme/web/releases/tag/v1", web("https://github.com/acme/web/releases/tag/v1")),
            ("https://github.com/acme/web/pull/new", web("https://github.com/acme/web/pull/new")),
            ("https://github.com//web/pull/7", web("https://github.com//web/pull/7")),
            ("https://linear.app/acme/project/eng-12", web("https://linear.app/acme/project/eng-12")),
            ("https://linear.app/acme/issue/UTF8", web("https://linear.app/acme/issue/UTF8")),
            ("https://example.com/issue/ENG-1", web("https://example.com/issue/ENG-1")),
            ("https://example.com/o/r/pull/3", web("https://example.com/o/r/pull/3")),
            ("https://docs.example.com", web("https://docs.example.com")),
            ("github.com/acme/web/pull/7", None),
            ("ENG-12", None),
            ("https://", None),
            ("", None),
        ];
        for (url, want) in cases {
            assert_eq!(&parse(url), want, "{url}");
        }
    }

    #[test]
    fn the_canonical_url_drops_slugs_queries_and_fragments() {
        let cases = [
            ("http://github.com/acme/web/pull/7/files?w=1", "https://github.com/acme/web/pull/7"),
            ("https://github.com/acme/web/issues/12#top", "https://github.com/acme/web/issues/12"),
            ("https://linear.app/acme/issue/eng-12/fix-login", "https://linear.app/acme/issue/ENG-12"),
            (" https://docs.example.com/a?b ", "https://docs.example.com/a?b"),
        ];
        for (url, want) in cases {
            assert_eq!(parse(url).unwrap().url(), want, "{url}");
        }
    }

    #[test]
    fn linear_identifiers_are_a_team_key_and_a_number() {
        for good in ["ENG-1", "AB-1234567", "A2-9"] {
            assert!(is_linear_identifier(good), "{good}");
        }
        for bad in ["eng-1", "E-1", "ENG-", "ENG-12345678", "ENG1", "2E-1", "ABCDEFGHIJK-1"] {
            assert!(!is_linear_identifier(bad), "{bad}");
        }
    }
}
