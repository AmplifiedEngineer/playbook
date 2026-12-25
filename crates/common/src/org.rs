// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! The GitHub organization names playbook trusts.
//!
//! The organization was renamed twice: `pragmatic-engineer`, then
//! `amplified-engineer`, then `amplifiedengineer`. GitHub redirects old names,
//! but nothing here may depend on that, and a binary, plugin or state folder
//! made before a rename still carries an old name. Code that builds a URL uses
//! the current name. Code that checks identity (a download or an attestation
//! today) accepts every name and tries the current one first. Plugin keys and
//! state folders follow in later changes.

/// The one place the current organization name is written. A macro, because
/// `concat!` takes only literals, and every repo constant below derives from it.
/// A later rename changes this line, adds the old name to `LEGACY_ORGS` and
/// updates the docs.
macro_rules! current_org {
    () => {
        "amplifiedengineer"
    };
}

/// The current organization.
pub const ORG: &str = current_org!();
/// Organizations before the latest rename, newest first. Old installs, old
/// releases and old state folders use them.
pub const LEGACY_ORGS: [&str; 2] = ["amplified-engineer", "pragmatic-engineer"];
/// Every organization name to accept, current name first.
pub const ORGS: [&str; 3] = [ORG, LEGACY_ORGS[0], LEGACY_ORGS[1]];

/// The playbook repository under the current organization.
pub const PLAYBOOK_REPO: &str = concat!(current_org!(), "/playbook");
/// Every name a build attestation of playbook may carry, newest first. The check
/// compares upper and lower case, and GitHub signed the current name in both forms.
pub const PLAYBOOK_REPOS: [&str; 4] = [
    "AmplifiedEngineer/playbook",
    PLAYBOOK_REPO,
    "amplified-engineer/playbook",
    "pragmatic-engineer/playbook",
];

/// The marketplace repository, for `claude plugin marketplace add`.
pub const MARKETPLACE_REPO: &str = concat!(current_org!(), "/marketplace");
/// The fully qualified Homebrew formula, for `brew install`.
pub const BREW_FORMULA: &str = concat!(current_org!(), "/tap/playbook");

/// Whether `owner` is the current or an old organization name, ignoring case.
pub fn is_playbook_org(owner: &str) -> bool {
    ORGS.iter().any(|o| o.eq_ignore_ascii_case(owner))
}

/// The old organization names that stand in for `owner`: all of them when
/// `owner` is the current organization, none for any other owner.
pub fn legacy_owners_for(owner: &str) -> &'static [&'static str] {
    if owner.eq_ignore_ascii_case(ORG) {
        &LEGACY_ORGS
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_accepted_and_the_current_one_comes_first() {
        assert_eq!(ORGS[0], ORG);
        assert!(is_playbook_org("amplifiedengineer"));
        assert!(is_playbook_org("Amplified-Engineer"));
        assert!(is_playbook_org("pragmatic-engineer"));
        assert!(!is_playbook_org("acme"));
    }

    #[test]
    fn only_the_current_org_has_legacy_stand_ins() {
        assert_eq!(legacy_owners_for("amplifiedengineer"), LEGACY_ORGS);
        assert!(legacy_owners_for("pragmatic-engineer").is_empty());
        assert!(legacy_owners_for("acme").is_empty());
    }

    #[test]
    fn the_repo_constants_follow_the_org_constants() {
        assert!(PLAYBOOK_REPOS[0].eq_ignore_ascii_case(PLAYBOOK_REPO));
        for (repo, org) in PLAYBOOK_REPOS[1..].iter().zip(ORGS) {
            assert_eq!(*repo, format!("{org}/playbook"));
        }
        assert_eq!(PLAYBOOK_REPO, format!("{ORG}/playbook"));
        assert_eq!(MARKETPLACE_REPO, format!("{ORG}/marketplace"));
        assert_eq!(BREW_FORMULA, format!("{ORG}/tap/playbook"));
    }
}
