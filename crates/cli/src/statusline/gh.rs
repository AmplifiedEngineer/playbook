// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! GitHub-facing helpers: remote parsing, ISO-8601
//! parsing and the detached cache refreshes.

use std::path::Path;

use super::refresh;

const CI_QUERY: &str = "query($owner: String!, $repo: String!, $branch: String!) { repository(owner: $owner, name: $repo) { ref(qualifiedName: $branch) { target { ... on Commit { statusCheckRollup { contexts(first: 100) { nodes { __typename ... on CheckRun { status conclusion } ... on StatusContext { state } } } } } } } } }";

/// Splits a scp-style, ssh or http(s) remote into `(host, path)`.
fn split_remote(url: &str) -> Option<(String, String)> {
    if let Some(rest) = url.strip_prefix("git@") {
        let (h, p) = rest.split_once(':')?;
        return Some((h.to_string(), p.to_string()));
    }
    if let Some(rest) = url.strip_prefix("ssh://git@") {
        let (h, p) = rest.split_once('/')?;
        return Some((h.split(':').next()?.to_string(), p.to_string()));
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (h, p) = rest.split_once('/')?;
    let h = h.rsplit('@').next()?;
    Some((h.split(':').next()?.to_string(), p.to_string()))
}

/// Parses a git remote URL into `(host, owner/repo)` for github.com and
/// `*.ghe.com`; `None` for anything else.
pub(crate) fn remote_parse(url: &str) -> Option<(String, String)> {
    let (host, path) = split_remote(url)?;
    if host.is_empty() || path.is_empty() {
        return None;
    }
    let path = path.strip_suffix(".git").unwrap_or(&path).to_string();
    if !(host == "github.com" || host.ends_with(".ghe.com")) || !path.contains('/') {
        return None;
    }
    Some((host, path))
}

/// Epoch seconds for a strict `YYYY-MM-DDTHH:MM:SSZ` UTC timestamp.
pub(crate) fn iso_to_epoch(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[19] != b'Z' {
        return None;
    }
    if b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        let part = s.get(a..z)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + sec)
}

/// Detached refresh of the cached `gh pr view` JSON.
pub(crate) fn refresh_pr(gh: &Path, cache: &Path, now: i64) {
    let args = [
        "pr",
        "view",
        "--json",
        "number,author,reviewDecision,state,mergedAt,closedAt,body,latestReviews,reviewRequests,statusCheckRollup",
    ];
    refresh::fire(gh, cache, now, &args.map(String::from), None, &[]);
}

/// Detached refresh of the cached branch-head CI rollup.
pub(crate) fn refresh_ci(gh: &Path, cache: &Path, now: i64, owner: &str, repo: &str, branch: &str) {
    let args = [
        "api".to_string(),
        "graphql".to_string(),
        "-f".to_string(),
        format!("owner={owner}"),
        "-f".to_string(),
        format!("repo={repo}"),
        "-f".to_string(),
        format!("branch={branch}"),
        "-f".to_string(),
        format!("query={CI_QUERY}"),
    ];
    refresh::fire(gh, cache, now, &args, None, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_parse_accepts_github_family_hosts_only() {
        let gh = |h: &str, p: &str| Some((h.to_string(), p.to_string()));
        assert_eq!(
            remote_parse("git@github.com:o/r.git"),
            gh("github.com", "o/r")
        );
        assert_eq!(
            remote_parse("https://u@github.com/o/r"),
            gh("github.com", "o/r")
        );
        assert_eq!(
            remote_parse("ssh://git@acme.ghe.com:22/o/r.git"),
            gh("acme.ghe.com", "o/r")
        );
        for (url, host) in [
            ("https://github.com/acme/widgets", "github.com"),
            ("ssh://git@github.com/acme/widgets.git", "github.com"),
            ("https://x-token@github.com/acme/widgets.git", "github.com"),
            ("https://acme.ghe.com/acme/widgets.git", "acme.ghe.com"),
            ("git@acme.ghe.com:acme/widgets.git", "acme.ghe.com"),
            ("ssh://git@acme.ghe.com/acme/widgets.git", "acme.ghe.com"),
        ] {
            assert_eq!(remote_parse(url), gh(host, "acme/widgets"), "{url}");
        }
        for url in [
            "https://bitbucket.org/acme/widgets.git",
            "git@github.acme.com:acme/widgets.git",
            "https://evilghe.com/acme/widgets.git",
            "some-garbage",
        ] {
            assert_eq!(remote_parse(url), None, "{url}");
        }
        assert_eq!(remote_parse("git@gitlab.com:o/r.git"), None);
        assert_eq!(remote_parse("https://github.com/owner"), None);
        assert_eq!(remote_parse("/local/path"), None);
        assert_eq!(remote_parse(""), None);
    }

    #[test]
    fn iso_to_epoch_parses_utc_and_rejects_other_shapes() {
        assert_eq!(iso_to_epoch("2026-07-08T00:00:00Z"), Some(1783468800));
        assert_eq!(iso_to_epoch("1970-01-01T00:00:01Z"), Some(1));
        assert_eq!(iso_to_epoch("2026-07-08 00:00:00"), None);
        assert_eq!(iso_to_epoch("2026-13-08T00:00:00Z"), None);
        assert_eq!(iso_to_epoch(""), None);
    }
}
