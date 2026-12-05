//! Bulk-clone support for GitHub orgs/users and GitLab groups/users.
//!
//! [`detect_bulk_from`] classifies a remote by URL shape; [`list_repos`]
//! enumerates a namespace through the forge's REST API. Archived repos
//! and forks are always skipped.

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::{Client, Response};
use reqwest::header::HeaderMap;
use serde::Deserialize;
use std::path::Path;
use url::Url;

use crate::RemoteSpec;

const PAGE_SIZE: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Forge {
    Github,
    Gitlab,
}

impl Forge {
    /// Stable identifier, stored in the registry as the bulk-clone source.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github-org",
            Self::Gitlab => "gitlab-group",
        }
    }

    const fn token_var(self) -> &'static str {
        match self {
            Self::Github => "GITHUB_TOKEN",
            Self::Gitlab => "GITLAB_TOKEN",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dispatch {
    Single,
    Bulk {
        forge: Forge,
        target: String,
    },
    /// `gitlab.com/...` — could be a group or a project; resolved by
    /// asking the API.
    BulkProbe {
        forge: Forge,
        target: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoEntry {
    pub name: String,
    pub clone_url: String,
}

/// Classifies a parsed remote based purely on its URL shape.
///
/// `original` is the raw user input — used to detect a `.git` suffix
/// that `parse_remote` strips during normalization.
#[must_use]
pub fn detect_bulk_from(spec: &RemoteSpec, original: &str) -> Dispatch {
    let trimmed = original.trim_end_matches('/');
    if Path::new(trimmed)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("git"))
    {
        return Dispatch::Single;
    }

    let segments: Vec<&str> = spec
        .repo_path
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    match (spec.host.as_str(), segments.as_slice()) {
        ("github.com", [org]) => Dispatch::Bulk {
            forge: Forge::Github,
            target: (*org).to_owned(),
        },
        ("gitlab.com", [_, ..]) => Dispatch::BulkProbe {
            forge: Forge::Gitlab,
            target: segments.join("/"),
        },
        _ => Dispatch::Single,
    }
}

/// Lists every non-archived, non-fork repository in `target`.
///
/// Organizations/groups are tried first, then users. Returns `Ok(None)`
/// when the namespace does not exist. Reads `GITHUB_TOKEN` /
/// `GITLAB_TOKEN` for private repositories.
///
/// # Errors
///
/// Returns an error on network failures, auth failures, rate limiting or
/// undecodable responses.
pub fn list_repos(forge: Forge, target: &str) -> Result<Option<Vec<RepoEntry>>> {
    let client = Client::builder()
        .user_agent(concat!("nanite/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to build HTTP client")?;
    let token = std::env::var(forge.token_var())
        .ok()
        .filter(|t| !t.is_empty());
    let token = token.as_deref();

    let (org_kind, user_kind) = match forge {
        Forge::Github => ("orgs", "users"),
        Forge::Gitlab => ("groups", "users"),
    };
    if let Some(repos) = fetch_namespace(&client, forge, org_kind, target, token)? {
        return Ok(Some(repos));
    }
    fetch_namespace(&client, forge, user_kind, target, token)
}

fn fetch_namespace(
    client: &Client,
    forge: Forge,
    kind: &str,
    target: &str,
    token: Option<&str>,
) -> Result<Option<Vec<RepoEntry>>> {
    let mut out = Vec::new();
    for page in 1.. {
        let url = page_url(forge, kind, target, page)?;
        let mut request = client.get(url);
        // Both forges accept PATs as a Bearer token. Use `Authorization`
        // (not GitLab's `PRIVATE-TOKEN`) because reqwest strips it on
        // cross-host redirects.
        if let Some(t) = token {
            request = request.bearer_auth(t);
        }
        if forge == Forge::Github {
            request = request
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
        }

        let response = request
            .send()
            .with_context(|| format!("{} network error", forge.as_str()))?;
        let Some(response) = check_status(forge, response)? else {
            // A 404 past page 1 is not "namespace missing"; don't let it
            // silently drop the pages already fetched.
            if page > 1 {
                bail!("{} returned 404 for page {page}", forge.as_str());
            }
            return Ok(None);
        };
        let more = has_next_page(forge, response.headers());
        let body = response
            .bytes()
            .with_context(|| format!("{} network error", forge.as_str()))?;

        let page_entries = decode_page(forge, &body)
            .with_context(|| format!("{} failed to decode page {page}", forge.as_str()))?;
        let empty = page_entries.is_empty();
        out.extend(page_entries);
        if !more || empty {
            break;
        }
    }
    Ok(Some(out))
}

fn page_url(forge: Forge, kind: &str, target: &str, page: u32) -> Result<Url> {
    let (base, leaf) = match forge {
        Forge::Github => ("https://api.github.com", "repos"),
        Forge::Gitlab => ("https://gitlab.com/api/v4", "projects"),
    };
    let mut url = Url::parse(base)?;
    // `push` percent-encodes `/`, which GitLab requires for nested groups.
    url.path_segments_mut()
        .map_err(|()| anyhow!("invalid API base {base}"))?
        .push(kind)
        .push(target)
        .push(leaf);
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("per_page", &PAGE_SIZE.to_string())
            .append_pair("page", &page.to_string());
        match forge {
            Forge::Github => {
                query.append_pair("type", "all");
            }
            Forge::Gitlab => {
                query.append_pair("archived", "false");
                if kind == "groups" {
                    query.append_pair("include_subgroups", "true");
                }
            }
        }
    }
    Ok(url)
}

/// `Ok(None)` on 404 so the caller can fall back to the user endpoint.
fn check_status(forge: Forge, response: Response) -> Result<Option<Response>> {
    let name = forge.as_str();
    let var = forge.token_var();
    match response.status().as_u16() {
        200 => Ok(Some(response)),
        404 => Ok(None),
        401 => bail!("authentication required for {name}: set the {var} environment variable"),
        403 => {
            let body = response.text().unwrap_or_default();
            if body.contains("rate limit") {
                bail!("{name} rate limited: API rate limit exceeded");
            }
            bail!(
                "authentication required for {name}: {var} lacks permission to read this namespace"
            );
        }
        429 => bail!("{name} rate limited: too many requests"),
        code => bail!("{name} returned HTTP {code}"),
    }
}

fn has_next_page(forge: Forge, headers: &HeaderMap) -> bool {
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    match forge {
        Forge::Github => header("link").is_some_and(|link| {
            link.split(',')
                .any(|s| s.contains("rel=\"next\"") || s.contains("rel=next"))
        }),
        Forge::Gitlab => header("x-next-page").is_some_and(|v| !v.trim().is_empty()),
    }
}

fn decode_page(forge: Forge, body: &[u8]) -> Result<Vec<RepoEntry>> {
    #[derive(Deserialize)]
    struct GithubRepo {
        name: String,
        clone_url: String,
        #[serde(default)]
        archived: bool,
        #[serde(default)]
        fork: bool,
    }

    #[derive(Deserialize)]
    struct GitlabProject {
        path: String,
        http_url_to_repo: String,
        #[serde(default)]
        forked_from_project: Option<serde_json::Value>,
    }

    Ok(match forge {
        Forge::Github => serde_json::from_slice::<Vec<GithubRepo>>(body)?
            .into_iter()
            .filter(|r| !r.archived && !r.fork)
            .map(|r| RepoEntry {
                name: r.name,
                clone_url: r.clone_url,
            })
            .collect(),
        Forge::Gitlab => serde_json::from_slice::<Vec<GitlabProject>>(body)?
            .into_iter()
            .filter(|p| p.forked_from_project.is_none())
            .map(|p| RepoEntry {
                name: p.path,
                clone_url: p.http_url_to_repo,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_remote;

    fn classify(input: &str) -> Dispatch {
        let spec = parse_remote(input).expect("parse_remote");
        detect_bulk_from(&spec, input)
    }

    fn bulk(target: &str) -> Dispatch {
        Dispatch::Bulk {
            forge: Forge::Github,
            target: target.to_owned(),
        }
    }

    fn probe(target: &str) -> Dispatch {
        Dispatch::BulkProbe {
            forge: Forge::Gitlab,
            target: target.to_owned(),
        }
    }

    #[test]
    fn classifies_urls() {
        assert_eq!(classify("https://github.com/icepuma"), bulk("icepuma"));
        assert_eq!(classify("git@github.com:icepuma"), bulk("icepuma"));
        assert_eq!(classify("github.com/icepuma"), bulk("icepuma"));
        assert_eq!(classify("github.com/icepuma/nanite"), Dispatch::Single);
        assert_eq!(
            classify("https://github.com/icepuma/nanite"),
            Dispatch::Single
        );
        assert_eq!(classify("https://github.com/icepuma.git"), Dispatch::Single);
        assert_eq!(
            classify("git@github.com:icepuma/nanite.git"),
            Dispatch::Single
        );
        assert_eq!(classify("https://gitlab.com/icepuma"), probe("icepuma"));
        assert_eq!(
            classify("https://gitlab.com/group/sub/leaf"),
            probe("group/sub/leaf")
        );
        assert_eq!(classify("https://bitbucket.org/icepuma"), Dispatch::Single);
        assert_eq!(
            classify("https://example.com/some/team/repo"),
            Dispatch::Single
        );
    }

    #[test]
    fn builds_api_urls() {
        assert_eq!(
            page_url(Forge::Github, "orgs", "icepuma", 2)
                .unwrap()
                .as_str(),
            "https://api.github.com/orgs/icepuma/repos?per_page=100&page=2&type=all"
        );
        assert_eq!(
            page_url(Forge::Gitlab, "groups", "group/sub", 1)
                .unwrap()
                .as_str(),
            "https://gitlab.com/api/v4/groups/group%2Fsub/projects?per_page=100&page=1&archived=false&include_subgroups=true"
        );
        assert_eq!(
            page_url(Forge::Gitlab, "users", "me", 1).unwrap().as_str(),
            "https://gitlab.com/api/v4/users/me/projects?per_page=100&page=1&archived=false"
        );
    }

    #[test]
    fn detects_next_page() {
        let mut headers = HeaderMap::new();
        assert!(!has_next_page(Forge::Github, &headers));
        headers.insert(
            "Link",
            "<https://x?page=2>; rel=\"next\", <https://x?page=5>; rel=\"last\""
                .parse()
                .unwrap(),
        );
        assert!(has_next_page(Forge::Github, &headers));
        headers.insert("Link", "<https://x?page=1>; rel=\"prev\"".parse().unwrap());
        assert!(!has_next_page(Forge::Github, &headers));

        headers.insert("X-Next-Page", "".parse().unwrap());
        assert!(!has_next_page(Forge::Gitlab, &headers));
        headers.insert("X-Next-Page", "3".parse().unwrap());
        assert!(has_next_page(Forge::Gitlab, &headers));
    }

    #[test]
    fn filters_archived_and_forks() {
        let github = br#"[
            {"name":"a","clone_url":"https://github.com/o/a.git"},
            {"name":"b","clone_url":"https://github.com/o/b.git","archived":true},
            {"name":"c","clone_url":"https://github.com/o/c.git","fork":true}
        ]"#;
        let names: Vec<_> = decode_page(Forge::Github, github)
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["a"]);

        let gitlab = br#"[
            {"path":"a","http_url_to_repo":"https://gitlab.com/g/a.git"},
            {"path":"b","http_url_to_repo":"https://gitlab.com/g/b.git","forked_from_project":{"id":1}}
        ]"#;
        let names: Vec<_> = decode_page(Forge::Gitlab, gitlab)
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["a"]);
    }
}
