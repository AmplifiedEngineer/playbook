// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! What `playbook setup` is made of, in words a person reads before saying yes.
//! One table of parts lives here. The plan, the questions, `--explain` and
//! the summary after a run all draw from it, so a description is written once.
//! The hooks live in one table too, in `init::wire`.

use crate::init::wire::{wired_hooks, Group, HookSpec};
use std::fmt::Write as _;

/// One part of `init`.
pub struct Part {
    /// The name used by `--explain <part>`.
    pub id: &'static str,
    /// Whether `init` asks about it. A part without a question runs every time.
    pub asked: bool,
    /// On or off when no flag, no answer and no config says otherwise.
    pub default_on: bool,
    /// The flag pair that decides it, empty when there is none.
    pub flags: &'static str,
    /// A short name for screens and lists.
    pub title: &'static str,
    /// One sentence that asks about the part. Empty when not asked.
    pub question: &'static str,
    /// One sentence: what the part does.
    pub summary: &'static str,
    /// The files it edits.
    pub files: &'static str,
    /// How to undo it.
    pub undo: &'static str,
    /// The full behaviour, for `--explain`.
    pub details: &'static str,
}

const SETTINGS_UNDO: &str =
    "`playbook uninstall` removes what `playbook setup` wrote. Backups of settings.json are saved next to it.";

/// Every part, in the order `init` shows and runs them.
pub const PARTS: &[Part] = &[
    Part {
        id: "plugin",
        asked: true,
        default_on: true,
        flags: "--plugin, --no-plugin",
        title: "Playbook plugin",
        question: "Install or update the playbook plugin in Claude Code?",
        summary: "Keeps the playbook plugin in Claude Code at the same version as this binary.",
        details: "Keeps the playbook plugin in step with this binary. It refreshes the amplifiedengineer marketplace and updates the plugin, or adds the marketplace and installs the plugin when none is installed, by running `claude plugin` commands. It also turns on auto-update for the amplifiedengineer marketplace in ~/.claude/settings.json when that key is missing, and keeps an explicit false. It stays off without a terminal and without `--yes`, and with `--yes` when `upgrade.plugin` is off, `PLAYBOOK_SKIP_PLUGIN_UPDATE` is set or a CI environment is detected. `--plugin` or `--only plugin` runs it anyway. A plugin you turned off in Claude Code stays off. A failure is reported and setup still succeeds.",
        files: "Claude Code's plugins (~/.claude/plugins, written by claude itself) and ~/.claude/settings.json (extraKnownMarketplaces.amplifiedengineer.autoUpdate)",
        undo: "Run `claude plugin uninstall playbook@amplifiedengineer` and `claude plugin marketplace remove amplifiedengineer`, and set extraKnownMarketplaces.amplifiedengineer.autoUpdate to false in ~/.claude/settings.json.",
    },
    Part {
        id: "hooks",
        asked: true,
        default_on: true,
        flags: "--hooks, --no-hooks",
        title: "Hooks",
        question: "Add the playbook hooks to ~/.claude/settings.json?",
        summary: "Adds safety guards and session helpers as Claude Code hooks.",
        details: "Adds playbook's hooks: safety guards, session helpers, memory and token hygiene checks. Also removes hook entries whose ~/.claude/hooks script is gone, after a backup.",
        files: "~/.claude/settings.json (the hooks block) and ~/.claude/.settings.base.json",
        undo: SETTINGS_UNDO,
    },
    Part {
        id: "statusline",
        asked: true,
        default_on: true,
        flags: "--statusline, --no-statusline",
        title: "Status line",
        question: "Use `playbook statusline` as the Claude Code status line?",
        summary: "Shows the model, git branch, PR and cost at the bottom of a session.",
        details: "Sets the statusLine key to `playbook statusline`, which reads the session data Claude Code passes to it.",
        files: "~/.claude/settings.json (the statusLine key)",
        undo: SETTINGS_UNDO,
    },
    Part {
        id: "security",
        asked: false,
        default_on: false,
        flags: "--security, --no-security",
        title: "Permission rules",
        question: "",
        summary: "Adds allow, ask and deny permission rules to Claude Code.",
        details: "Adds permission rules (allow, ask, deny). Off unless you pass --security or set `security.defaults`. It is never asked about. Update control stays with you, `playbook upgrade` and Homebrew.",
        files: "~/.claude/settings.json (the permissions block)",
        undo: "Run `playbook setup --no-security`, then delete the permissions entries from settings.json by hand. Setup never removes a value you have.",
    },
    Part {
        id: "system-prompt",
        asked: true,
        default_on: true,
        flags: "--system-prompt, --no-system-prompt",
        title: "System prompt",
        question: "Copy the playbook system prompt for `pb cc` to use?",
        summary: "Gives `pb cc` and `playbook cc` the playbook system prompt.",
        details: "Copies the system prompt `pb cc`, `playbook cc` and `playbook ccd` load, and stores the answer as `systemPrompt.enabled`. A no stores false, so `pb cc` starts with Claude Code's own prompt. An existing copy is refreshed on every run, unless you edited it. A plain `claude` never loads it. `--yes` leaves it off when `systemPrompt.enabled` is false, or on an earlier install that had none.",
        files: "~/.ae/playbook/prompts/SYSTEM_PROMPT.md and ~/.ae/playbook (the key `systemPrompt.enabled`)",
        undo: "Run `playbook config set systemPrompt.enabled false`. `playbook uninstall` removes the file.",
    },
    Part {
        id: "short-name",
        asked: true,
        default_on: true,
        flags: "--short-name, --no-short-name",
        title: "Short name",
        question: "Add `pb` as a short name for `playbook`?",
        summary: "Makes `pb` run playbook, so `pb cc` starts a session.",
        details: "Passes when a `pb` on PATH already runs this binary, as after install.sh or Homebrew. Otherwise, when no other `pb` is on PATH and playbook sits in the install folder `playbook uninstall` knows, it adds the relative symlink `pb -> playbook` there. It leaves any other `pb` alone, and prints the `ln -s` command to run by hand when playbook sits outside the install folder. A yes or no is stored as `launcher.shortName`, and a stored no keeps `--yes` from adding the link.",
        files: "the playbook install folder (the `pb` symlink) and ~/.ae/playbook (the key `launcher.shortName`)",
        undo: "Delete `pb` from the install folder and run `playbook config set launcher.shortName false`. `playbook uninstall --remove-binary` also removes the link.",
    },
    Part {
        id: "completions",
        asked: true,
        default_on: true,
        flags: "--completions, --no-completions",
        title: "Tab completion",
        question: "Install tab completion for `playbook` and `pb` in your shell?",
        summary: "Adds tab completion for `playbook` and `pb` in your shell.",
        details: "Writes a small file for the shell in $SHELL, for `playbook` and `pb`. It asks the installed binary for the real script, so an upgrade needs no rewrite and a missing binary breaks nothing. For zsh the file is a loader that does its work on the first Tab press, and setup adds one marked line to ~/.zshrc that sources it, creating the file when it is missing. Setup rewrites a loader it wrote, keeps a file it did not write, and does not touch an edited line. Asked once per run for one shell: run `playbook setup --only completions` from each shell you use. Without a terminal and without `--yes` it stays off.",
        files: "bash: ~/.local/share/bash-completion/completions/playbook and pb; fish: ~/.config/fish/completions/playbook.fish and pb.fish; zsh: ~/.local/share/playbook/completions.zsh and one line in ~/.zshrc",
        undo: "`playbook uninstall` removes the files and the zsh line it wrote, after a backup of ~/.zshrc.",
    },
    Part {
        id: "policy-guard",
        asked: true,
        default_on: false,
        flags: "--policy-guard, --no-policy-guard",
        title: "Policy guard",
        question: "Turn on the policy guard?",
        summary: "Blocks commands that skip checks or signing, and writes to protected files.",
        details: "Stores `hooks.policyGuard.enabled` true. The hook entry `playbook hook policy-guard` is always in settings.json, and it allows every call while the key is false. It is off by default, and `--yes` leaves it off. See docs/guides/08-policy-guard.md for every rule.",
        files: "~/.ae/playbook (the key `hooks.policyGuard.enabled`)",
        undo: "Run `playbook config set --global hooks.policyGuard.enabled false`. `POLICY_GUARD=0` in the environment switches it off for one session.",
    },
    Part {
        id: "attribution",
        asked: true,
        default_on: false,
        flags: "--attribution (ON), --no-attribution (OFF, the default)",
        title: "Attribution",
        question: "Let Claude Code add its attribution to commits and pull requests?",
        summary: "Decides if Claude Code adds its Co-Authored-By trailer and session link.",
        details: "ON removes the `attribution` keys playbook wrote to ~/.claude/settings.json, each key that holds exactly the off value, so Claude Code adds its attribution again; a key with your own value stays. OFF, the default, sets `attribution` to `{\"commit\": \"\", \"pr\": \"\", \"sessionUrl\": false}`: only missing keys are added, and a key that holds your own value is replaced only with `--no-attribution`. The choice is stored as `attribution.enabled`, so `--yes` and `--only attribution` keep it. A project or managed settings file can still set its own value.",
        files: "~/.claude/settings.json (the attribution key) and ~/.ae/playbook (the key `attribution.enabled`)",
        undo: "Run `playbook setup --only attribution` with the other flag: `--attribution` for ON, `--no-attribution` for OFF. A backup of settings.json is saved next to it.",
    },
    Part {
        id: "codex-hooks",
        asked: true,
        default_on: false,
        flags: "--codex-hooks, --no-codex-hooks",
        title: "Codex guards",
        question: "Add the playbook Bash guards to Codex?",
        summary: "Adds two playbook Bash guards to Codex hooks.",
        details: "Adds two PreToolUse entries on Bash to ~/.codex/hooks.json, keeping every other entry, after a backup. It runs only when Codex is found (a ~/.codex folder or a codex program on PATH). Codex continues when a hook fails, so the guards are best effort. It is off by default, and `--yes` leaves it off.",
        files: "~/.codex/hooks.json",
        undo: "`playbook uninstall` removes the entries it wrote, after a backup. Or delete the two `playbook hook` entries by hand.",
    },
    Part {
        id: "trust",
        asked: false,
        default_on: true,
        flags: "",
        title: "Trust",
        question: "",
        summary: "Marks the playbook folder as trusted, so Claude Code skips its trust dialog.",
        details: "Adds an entry for ~/.ae/playbook to ~/.claude.json, only when that file exists.",
        files: "~/.claude.json (only when the file exists)",
        undo: "Remove the entry for ~/.ae/playbook from ~/.claude.json.",
    },
];

/// A part by id.
pub fn part(id: &str) -> Option<&'static Part> {
    PARTS.iter().find(|p| p.id == id)
}

/// The question for an asked part. Panics on a bad id, which a test rules out.
pub fn question(id: &str) -> &'static str {
    part(id).map_or("", |p| p.question)
}

/// Every part id, for the flag's value list.
pub fn ids() -> Vec<&'static str> {
    PARTS.iter().map(|p| p.id).collect()
}

/// The short plan printed before the first question.
pub fn plan() -> String {
    let mut out = String::from("playbook setup can do the following. You choose each part.\n\n");
    for p in PARTS.iter().filter(|p| p.asked) {
        let default = if p.default_on { "on" } else { "off" };
        let _ = writeln!(
            out,
            "  {}  ({default} by default)\n    {}\n    Edits: {}",
            p.id, p.summary, p.files
        );
    }
    let _ = writeln!(
        out,
        "\nThese run every time and are not asked about: {}.",
        PARTS
            .iter()
            .filter(|p| !p.asked)
            .map(|p| p.id)
            .collect::<Vec<_>>()
            .join(", ")
    );
    out.push_str(
        "See the details with `playbook setup --explain`, or the changes for your machine with `playbook setup --dry-run`.\n\n",
    );
    out
}

/// What to print after a real run: one line per part that changed, with how to
/// undo it, then where the backups are. Empty when nothing changed.
pub fn summary(changed_steps: &[&str], on_parts: &[&str]) -> String {
    let mut ids: Vec<&str> = Vec::new();
    for step in changed_steps {
        if *step == "settings" {
            // The settings merge carries the status line and the security defaults.
            ids.extend(
                ["statusline", "security"]
                    .iter()
                    .filter(|p| on_parts.contains(p)),
            );
        } else {
            ids.push(step);
        }
    }
    let parts: Vec<&Part> = ids.into_iter().filter_map(part).collect();
    if parts.is_empty() {
        return String::new();
    }
    let mut out = String::from("\nWhat changed and how to undo it:\n");
    for p in parts {
        let _ = writeln!(out, "  {}: edited {}. Undo: {}", p.id, p.files, p.undo);
    }
    out.push_str(
        "Backups of settings.json are saved next to it as settings.json.bak.<time>. Run `playbook uninstall --dry-run` to preview a full removal.\n",
    );
    out
}

/// What one part is, for `--explain`. The hooks part also lists every hook.
pub fn explain_part(p: &Part) -> String {
    let mut out = format!(
        "{} ({})\n  What it does: {}\n  Details: {}\n  What it edits: {}\n",
        p.id, p.title, p.summary, p.details, p.files
    );
    let default = if p.default_on { "on" } else { "off" };
    if p.asked {
        let _ = writeln!(out, "  Question: {}", p.question);
        let _ = writeln!(out, "  If no: {}", super::wizard::decline_line(p.id));
    }
    let _ = writeln!(out, "  Default: {default}");
    if !p.flags.is_empty() {
        let _ = writeln!(out, "  Flags: {}", p.flags);
    }
    let _ = writeln!(out, "  How to undo: {}", p.undo);
    if p.id == "hooks" {
        out.push_str("\n  The hooks it adds:\n");
        for line in hooks_list().lines() {
            let _ = writeln!(out, "  {line}");
        }
    }
    out
}

/// `--explain` with no part, or with one part id.
pub fn explain(which: Option<&str>) -> Result<String, String> {
    match which {
        None => Ok(PARTS
            .iter()
            .map(explain_part)
            .collect::<Vec<_>>()
            .join("\n")),
        Some(id) => part(id)
            .map(explain_part)
            .ok_or_else(|| format!("unknown part `{id}`. Choose one of: {}", ids().join(", "))),
    }
}

fn matcher_label(spec: &HookSpec) -> &'static str {
    spec.matcher.unwrap_or("any")
}

/// Every hook, grouped by purpose: event, matcher, name and one line of purpose.
pub fn hooks_list() -> String {
    let mut out = String::new();
    for group in Group::ALL {
        let _ = writeln!(out, "{}", group.label());
        for h in wired_hooks().filter(|h| h.group == group) {
            let _ = writeln!(
                out,
                "  {} [{}] {}: {}",
                h.event,
                matcher_label(h),
                h.name,
                h.purpose
            );
        }
        out.push('\n');
    }
    out.push_str("Details: docs/reference/hooks.md in the playbook repo.\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX_SUMMARY_CHARS: usize = 120;
    const STALE_ROOTS: &[&str] = &["~/.config/playbook", "~/.config/ae"];

    #[test]
    fn every_asked_part_has_one_question_and_names_its_files() {
        for p in PARTS.iter().filter(|p| p.asked) {
            assert!(p.question.ends_with('?'), "{}: {}", p.id, p.question);
            assert_eq!(p.question.matches('?').count(), 1, "{}", p.id);
            assert!(!p.files.is_empty(), "{} names no file", p.id);
        }
    }

    #[test]
    fn every_summary_is_one_short_sentence() {
        for p in PARTS {
            assert!(!p.title.is_empty(), "{} has no title", p.id);
            let n = p.summary.chars().count();
            assert!(n > 0 && n <= MAX_SUMMARY_CHARS, "{}: {n} chars", p.id);
            assert!(p.summary.ends_with('.'), "{}", p.id);
            assert_eq!(p.summary.matches(". ").count(), 0, "{}", p.id);
        }
    }

    #[test]
    fn the_details_do_not_repeat_the_summary() {
        for p in PARTS {
            let first = p.details.split(". ").next().unwrap_or_default();
            assert!(!p.summary.starts_with(first), "{}", p.id);
        }
    }

    #[test]
    fn no_part_names_an_old_root() {
        for p in PARTS {
            let text = [p.question, p.summary, p.details, p.files, p.undo].concat();
            for root in STALE_ROOTS {
                assert!(!text.contains(root), "{} names {root}", p.id);
            }
        }
    }

    #[test]
    fn a_part_that_is_not_asked_has_no_question() {
        for p in PARTS.iter().filter(|p| !p.asked) {
            assert!(p.question.is_empty(), "{}", p.id);
        }
    }

    #[test]
    fn the_part_ids_are_unique() {
        let mut ids = ids();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PARTS.len());
    }

    #[test]
    fn explain_names_every_part_when_none_is_given() {
        let text = explain(None).unwrap();
        for p in PARTS {
            assert!(
                text.contains(&format!("{} ({})\n  What it does", p.id, p.title)),
                "{}",
                p.id
            );
        }
    }

    #[test]
    fn explain_gives_the_question_and_the_no_line_of_each_asked_part() {
        for p in PARTS.iter().filter(|p| p.asked) {
            let text = explain_part(p);
            assert!(
                text.contains(&format!("  Question: {}\n", p.question)),
                "{}",
                p.id
            );
            assert!(text.contains("  If no: "), "{}", p.id);
        }
    }

    #[test]
    fn explain_of_an_unknown_part_lists_the_known_ones() {
        let err = explain(Some("nope")).unwrap_err();
        assert!(err.contains("hooks") && err.contains("statusline"), "{err}");
    }

    #[test]
    fn the_hooks_list_names_every_wired_hook() {
        let text = hooks_list();
        for h in wired_hooks() {
            assert!(
                text.contains(h.name) && text.contains(h.purpose),
                "{}",
                h.name
            );
        }
    }

    #[test]
    fn the_plan_names_every_asked_part_with_the_files_it_edits() {
        let text = plan();
        for p in PARTS.iter().filter(|p| p.asked) {
            assert!(text.contains(p.id) && text.contains(p.summary), "{}", p.id);
            assert!(text.contains(&format!("Edits: {}", p.files)), "{}", p.id);
        }
        assert!(text.contains("--dry-run") && text.contains("--explain"));
    }

    #[test]
    fn the_summary_says_how_to_undo_each_changed_part() {
        let text = summary(&["hooks", "completions"], &[]);
        assert!(
            text.contains("hooks: edited ~/.claude/settings.json"),
            "{text}"
        );
        assert!(text.contains("completions: edited"), "{text}");
        assert!(text.contains("playbook uninstall"), "{text}");
        assert!(text.contains("settings.json.bak"), "{text}");
    }

    #[test]
    fn the_settings_step_is_reported_as_the_parts_that_use_it() {
        let text = summary(&["settings"], &["statusline"]);
        assert!(text.contains("statusline: edited"), "{text}");
        assert!(!text.contains("security:"), "{text}");
    }

    #[test]
    fn there_is_no_part_for_the_retired_settings_flag() {
        assert!(part("settings").is_none());
    }

    #[test]
    fn the_summary_is_empty_when_nothing_changed() {
        assert_eq!(summary(&[], &[]), "");
        assert_eq!(summary(&["unknown-step"], &[]), "");
        assert_eq!(summary(&["settings"], &[]), "");
    }

    #[test]
    fn no_text_in_the_catalog_uses_a_dash() {
        let all = format!("{}{}{}", plan(), explain(None).unwrap(), hooks_list());
        assert!(!all.contains('\u{2014}') && !all.contains('\u{2013}'));
    }
}
