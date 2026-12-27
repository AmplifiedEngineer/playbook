// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! Pure text renderers. Each takes `Caps` and returns a `String`.

use super::Caps;
use ae_tui::theme::Theme;
use ratatui::style::Color;
use std::fmt::Write as _;

/// Where a wizard screen sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub index: usize,
    pub total: usize,
}

/// One decision with its two outcomes spelled out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Stable name, also used by flags.
    pub id: String,
    /// Screen title.
    pub title: String,
    /// What this part does, in plain words.
    pub explain: String,
    /// Lines shown under "If you accept".
    pub accept: Vec<String>,
    /// Lines shown under "If you decline".
    pub decline: Vec<String>,
    /// Whether yes is the recommended answer.
    pub recommended: bool,
    /// The question asked at the bottom.
    pub question: String,
}

/// How one action landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Done,
    Unchanged,
    Skipped,
    Failed,
    /// Would happen on a real run (a dry run).
    Planned,
    /// Worth a look, not an error.
    Warn,
    /// Context, not an action.
    Info,
}

/// One row of the final summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryRow {
    pub name: String,
    pub on: bool,
    pub detail: String,
}

const RESET: &str = "\x1b[0m";

#[derive(Clone, Copy)]
enum Tone {
    Bold,
    Dim,
    Green,
    Yellow,
    Red,
    Cyan,
}

/// Replace control characters other than newline with `?`, so text from files
/// or commands cannot move the cursor, fake a status or send terminal commands.
pub fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| if c != '\n' && c.is_control() { '?' } else { c })
        .collect()
}

fn paint(caps: &Caps, tone: Tone, text: &str) -> String {
    let text = sanitize(text);
    if !caps.color {
        return text;
    }
    let palette = Theme::Standard.palette(caps.depth);
    let ink = match tone {
        Tone::Bold => return format!("\x1b[1m{text}{RESET}"),
        Tone::Dim => palette.inactive,
        Tone::Green => palette.live,
        Tone::Yellow => palette.warn,
        Tone::Red => palette.error,
        Tone::Cyan => palette.hi,
    };
    format!("\x1b[{}m{text}{RESET}", foreground(palette.color(ink)))
}

/// The SGR parameters that set `color` as the text color.
fn foreground(color: Color) -> String {
    let basic: u8 = match color {
        Color::Rgb(r, g, b) => return format!("38;2;{r};{g};{b}"),
        Color::Indexed(index) => return format!("38;5;{index}"),
        Color::Black => 30,
        Color::Red => 31,
        Color::Green => 32,
        Color::Yellow => 33,
        Color::Blue => 34,
        Color::Magenta => 35,
        Color::Cyan => 36,
        Color::Gray => 37,
        Color::DarkGray => 90,
        Color::LightRed => 91,
        Color::LightGreen => 92,
        Color::LightYellow => 93,
        Color::LightBlue => 94,
        Color::LightMagenta => 95,
        Color::LightCyan => 96,
        Color::White => 97,
        Color::Reset => 39,
    };
    basic.to_string()
}

/// The symbol for a status, falling back to ASCII words.
pub fn symbol(caps: &Caps, status: Status) -> &'static str {
    match (caps.unicode, status) {
        (true, Status::Done) => "\u{2714}",
        (true, Status::Unchanged) => "=",
        (true, Status::Skipped) => "\u{25CB}",
        (true, Status::Failed) => "\u{2718}",
        (true, Status::Planned) => "\u{2192}",
        (true, Status::Warn) => "!",
        (true, Status::Info) => "i",
        (false, Status::Done) => "[ok]",
        (false, Status::Unchanged) => "[=]",
        (false, Status::Skipped) => "[skip]",
        (false, Status::Failed) => "[fail]",
        (false, Status::Planned) => "[plan]",
        (false, Status::Warn) => "[warn]",
        (false, Status::Info) => "[info]",
    }
}

fn rule(caps: &Caps) -> String {
    let ch = if caps.unicode { "\u{2500}" } else { "-" };
    ch.repeat(caps.width.min(60))
}

/// Wrap `text` to `width` columns, indenting every line by `indent` spaces.
pub fn wrap(text: &str, width: usize, indent: usize) -> String {
    let text = sanitize(text);
    let room = width.saturating_sub(indent).max(10);
    let pad = " ".repeat(indent);
    let mut lines: Vec<String> = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let need = if line.is_empty() { 0 } else { 1 } + word.chars().count();
            if !line.is_empty() && line.chars().count() + need > room {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
        .into_iter()
        .map(|l| if l.is_empty() { l } else { format!("{pad}{l}") })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A bold heading with a rule under it.
pub fn heading(caps: &Caps, text: &str) -> String {
    format!("{}\n{}\n", paint(caps, Tone::Bold, text), rule(caps))
}

fn bullet_lines(caps: &Caps, lines: &[String], sign: &str, tone: Tone) -> String {
    let mut out = String::new();
    for l in lines {
        let wrapped = wrap(l, caps.width, 4);
        let mut it = wrapped.lines();
        if let Some(first) = it.next() {
            let _ = writeln!(out, "  {} {}", paint(caps, tone, sign), first.trim_start());
        }
        for rest in it {
            let _ = writeln!(out, "{rest}");
        }
    }
    out
}

/// One decision screen: counter, title, explanation, both outcomes.
pub fn step_screen(caps: &Caps, step: Step, choice: &Choice) -> String {
    let mut out = String::new();
    let counter = format!("Step {} of {}", step.index, step.total);
    let rec = if choice.recommended {
        "recommended: yes"
    } else {
        "recommended: no"
    };
    let _ = writeln!(
        out,
        "\n{}  {}  {}",
        paint(caps, Tone::Cyan, &counter),
        paint(caps, Tone::Bold, &choice.title),
        paint(caps, Tone::Dim, &format!("({rec})"))
    );
    let _ = writeln!(out, "{}", rule(caps));
    let _ = writeln!(out, "{}\n", wrap(&choice.explain, caps.width, 0));
    let _ = writeln!(out, "{}", paint(caps, Tone::Green, "If you accept:"));
    out.push_str(&bullet_lines(caps, &choice.accept, "+", Tone::Green));
    let _ = writeln!(out, "\n{}", paint(caps, Tone::Yellow, "If you decline:"));
    out.push_str(&bullet_lines(caps, &choice.decline, "-", Tone::Yellow));
    out.push('\n');
    out
}

/// The prompt line under a screen. `back` shows the back key from step 2 on,
/// `skip` the skip key on question screens.
pub fn prompt_line(
    caps: &Caps,
    question: &str,
    default_yes: bool,
    back: bool,
    skip: bool,
) -> String {
    let yn = if default_yes { "Y/n" } else { "y/N" };
    let mut keys = yn.to_string();
    if back {
        keys.push_str(", b back");
    }
    if skip {
        keys.push_str(", s skip");
    }
    keys.push_str(", q quit");
    format!(
        "{} {} ",
        paint(caps, Tone::Bold, question),
        paint(caps, Tone::Dim, &format!("[{keys}]"))
    )
}

/// The choices before anything changes.
pub fn summary(caps: &Caps, rows: &[SummaryRow], step: Step) -> String {
    let title = format!(
        "Step {} of {}  Summary of your choices",
        step.index, step.total
    );
    let mut out = heading(caps, &title);
    let w = rows
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0);
    for r in rows {
        let (word, tone) = if r.on {
            ("on ", Tone::Green)
        } else {
            ("off", Tone::Yellow)
        };
        let _ = writeln!(
            out,
            "  {:<w$}  {}  {}",
            sanitize(&r.name),
            paint(caps, tone, word),
            sanitize(&r.detail),
            w = w
        );
    }
    out.push('\n');
    out
}

/// The word that says how a step landed. `playbook setup`, `install`,
/// `upgrade` and `migrate` print these same four words.
pub const CHANGED: &str = "changed";
pub const ALREADY_DONE: &str = "already done";
pub const SKIPPED: &str = "skipped";
pub const FAILED: &str = "FAILED";

/// The word for a status: the four step words, or a short name for the rest.
pub fn step_word(status: Status) -> &'static str {
    match status {
        Status::Done => CHANGED,
        Status::Unchanged => ALREADY_DONE,
        Status::Skipped => SKIPPED,
        Status::Failed => FAILED,
        Status::Planned => "planned",
        Status::Warn => "warning",
        Status::Info => "info",
    }
}

/// One step as plain text, `name: word - detail`, the same in every flow.
pub fn plain_step(name: &str, word: &str, detail: &str) -> String {
    format!("{name}: {word} - {detail}")
}

/// The mark that leads a progress line for `status`.
fn mark(caps: &Caps, status: Status) -> String {
    let tone = match status {
        Status::Done => Tone::Green,
        Status::Unchanged => Tone::Dim,
        Status::Skipped => Tone::Yellow,
        Status::Failed => Tone::Red,
        Status::Planned => Tone::Cyan,
        Status::Warn => Tone::Yellow,
        Status::Info => Tone::Dim,
    };
    paint(caps, tone, symbol(caps, status))
}

/// One progress line: symbol, action, detail.
pub fn progress_line(caps: &Caps, status: Status, name: &str, detail: &str) -> String {
    let mark = mark(caps, status);
    if name.is_empty() {
        return format!("{mark} {}", sanitize(detail));
    }
    format!("{mark} {}  {}", sanitize(name), sanitize(detail))
}

/// One setup step line: the mark, then `name: word - detail`, the plain line
/// the other flows print.
pub fn step_line(caps: &Caps, status: Status, name: &str, detail: &str) -> String {
    format!(
        "{} {}",
        mark(caps, status),
        plain_step(&sanitize(name), step_word(status), &sanitize(detail))
    )
}

/// How many actions landed each way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub done: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub failed: usize,
    pub planned: usize,
    pub warned: usize,
}

impl Counts {
    pub fn tally(statuses: &[Status]) -> Self {
        let mut c = Self::default();
        for s in statuses {
            match s {
                Status::Done => c.done += 1,
                Status::Unchanged => c.unchanged += 1,
                Status::Info => {}
                Status::Planned => c.planned += 1,
                Status::Warn => c.warned += 1,
                Status::Skipped => c.skipped += 1,
                Status::Failed => c.failed += 1,
            }
        }
        c
    }
}

/// Counts and the suggested next commands.
pub fn next_steps(caps: &Caps, counts: Counts, steps: &[&str]) -> String {
    let Counts {
        done,
        unchanged,
        skipped,
        failed,
        planned,
        warned,
    } = counts;
    let mut out =
        format!("\n{done} done, {unchanged} unchanged, {skipped} skipped, {failed} failed");
    if planned > 0 {
        let _ = write!(out, ", {planned} planned");
    }
    if warned > 0 {
        let _ = write!(out, ", {warned} warnings");
    }
    out.push('\n');
    if !steps.is_empty() {
        out.push('\n');
        out.push_str(&heading(caps, "Next steps"));
        for s in steps {
            let _ = writeln!(out, "  {}", wrap(s, caps.width, 2).trim_start());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ae_tui::theme::ColorDepth;

    fn choice() -> Choice {
        Choice {
            id: "completions".into(),
            title: "Shell completion".into(),
            explain: "Installs tab completion for playbook and pb in your shell.".into(),
            accept: vec![
                "Writes ~/.local/share/playbook/completions.zsh".into(),
                "Adds one marked line to ~/.zshrc".into(),
            ],
            decline: vec!["Nothing is written. Tab completion stays off.".into()],
            recommended: true,
            question: "Add it?".into(),
        }
    }

    #[test]
    fn step_screen_plain_snapshot() {
        let got = step_screen(&Caps::plain(80), Step { index: 3, total: 7 }, &choice());
        let want = "\nStep 3 of 7  Shell completion  (recommended: yes)\n\
------------------------------------------------------------\n\
Installs tab completion for playbook and pb in your shell.\n\n\
If you accept:\n  \
+ Writes ~/.local/share/playbook/completions.zsh\n  \
+ Adds one marked line to ~/.zshrc\n\n\
If you decline:\n  \
- Nothing is written. Tab completion stays off.\n\n";
        assert_eq!(got, want);
    }

    #[test]
    fn color_wraps_text_in_escape_codes_and_plain_does_not() {
        let mut c = Caps::plain(80);
        assert!(!heading(&c, "Hi").contains('\x1b'));
        c.color = true;
        assert!(heading(&c, "Hi").starts_with("\x1b[1mHi\x1b[0m"));
    }

    #[test]
    fn a_status_color_follows_the_shared_theme_at_each_depth() {
        // Arrange
        let mut caps = Caps::plain(80);
        caps.color = true;
        let cases = [
            (ColorDepth::True, "\x1b[38;2;92;200;255mx\x1b[0m"),
            (ColorDepth::Ansi16, "\x1b[36mx\x1b[0m"),
        ];

        for (depth, expected) in cases {
            // Act
            caps.depth = depth;
            let painted = paint(&caps, Tone::Cyan, "x");

            // Assert
            assert_eq!(painted, expected, "{depth:?}");
        }
    }

    #[test]
    fn narrow_width_wraps_long_lines() {
        let mut ch = choice();
        ch.explain = "word ".repeat(30);
        let out = step_screen(&Caps::plain(40), Step { index: 1, total: 2 }, &ch);
        assert!(out.lines().all(|l| l.chars().count() <= 60), "{out}");
    }

    #[test]
    fn progress_lines_use_ascii_or_unicode_symbols() {
        let a = Caps::plain(80);
        assert_eq!(
            progress_line(&a, Status::Done, "hooks", "29 entries added"),
            "[ok] hooks  29 entries added"
        );
        assert_eq!(
            progress_line(&a, Status::Skipped, "aliases", "you chose off"),
            "[skip] aliases  you chose off"
        );
        assert_eq!(
            progress_line(&a, Status::Failed, "path", "cannot write"),
            "[fail] path  cannot write"
        );
        let mut u = a;
        u.unicode = true;
        assert!(progress_line(&u, Status::Done, "x", "y").starts_with('\u{2714}'));
    }

    #[test]
    fn summary_aligns_names() {
        let rows = vec![
            SummaryRow {
                name: "hooks".into(),
                on: true,
                detail: "29 entries".into(),
            },
            SummaryRow {
                name: "system-prompt".into(),
                on: false,
                detail: "not installed".into(),
            },
        ];
        let got = summary(&Caps::plain(80), &rows, Step { index: 3, total: 3 });
        assert!(got.contains("  hooks          on   29 entries\n"), "{got}");
        assert!(
            got.contains("  system-prompt  off  not installed\n"),
            "{got}"
        );
    }

    #[test]
    fn next_steps_counts_and_lists() {
        let got = next_steps(
            &Caps::plain(80),
            Counts::tally(&[
                Status::Done,
                Status::Done,
                Status::Unchanged,
                Status::Skipped,
                Status::Skipped,
                Status::Skipped,
            ]),
            &["Open a new terminal."],
        );
        assert!(got.contains("2 done, 1 unchanged, 3 skipped, 0 failed"));
        assert!(got.contains("Next steps"));
        assert!(got.contains("  Open a new terminal."));
    }

    #[test]
    fn prompt_shows_back_only_after_the_first_step() {
        let c = Caps::plain(80);
        assert_eq!(
            prompt_line(&c, "Add it?", true, false, true),
            "Add it? [Y/n, s skip, q quit] "
        );
        assert_eq!(
            prompt_line(&c, "Add it?", false, true, true),
            "Add it? [y/N, b back, s skip, q quit] "
        );
    }

    #[test]
    fn control_characters_in_text_are_neutralised() {
        let c = Caps::plain(80);
        let line = progress_line(&c, Status::Done, "a\x1b[2Jb", "x\ry\x07");
        assert_eq!(line, "[ok] a?[2Jb  x?y?");
        assert_eq!(sanitize("a\nb"), "a\nb");
    }

    #[test]
    fn wrapped_lines_fit_the_width() {
        let mut ch = choice();
        ch.explain = "word ".repeat(30);
        ch.accept = vec!["long ".repeat(20)];
        let out = step_screen(&Caps::plain(40), Step { index: 1, total: 2 }, &ch);
        for l in out.lines().skip(3) {
            assert!(l.chars().count() <= 40, "{l:?}");
        }
    }

    #[test]
    fn wrap_keeps_blank_lines_and_indents() {
        assert_eq!(wrap("a b\n\nc", 80, 2), "  a b\n\n  c");
    }
}
