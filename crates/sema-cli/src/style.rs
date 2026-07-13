//! Cortex look & feel for the `sema` CLI's human-facing surfaces.
//!
//! The palette and truecolor SGR helpers are ported from the first-party
//! Cortex Control theme (`src/cortex_cli/code/theme.py` in the monorepo), so
//! `sema` on a TTY feels like the rest of Cortex. Every helper is a pure
//! string builder gated on one [`styled`] decision: when styling is off, each
//! helper returns its input verbatim, so piped / machine-consumed byte
//! streams stay byte-identical to the unstyled CLI.

use std::io::IsTerminal;

pub type Rgb = (u8, u8, u8);

// Cortex Control palette (dark theme) — mirrors `control/plane/public/styles.css`.
pub const BG: Rgb = (0x0B, 0x0D, 0x10);
pub const LINE: Rgb = (0x2B, 0x35, 0x45);
pub const TEXT: Rgb = (0xEE, 0xF3, 0xFF);
pub const MUTED: Rgb = (0x8A, 0x9A, 0xB5);
pub const ACCENT: Rgb = (0x53, 0xCF, 0xC3); // teal
pub const ACCENT2: Rgb = (0x8F, 0xB6, 0xFF); // light blue
pub const OK: Rgb = (0x4A, 0xDE, 0x80); // green
pub const WARN: Rgb = (0xFB, 0xBF, 0x24); // amber
pub const ERROR: Rgb = (0xFB, 0x71, 0x85); // red

// Mascot greens (the Cortex gizmo).
pub const MONSTER: Rgb = (0x4A, 0xDE, 0x80);
pub const MONSTER_DARK: Rgb = (0x1F, 0x9E, 0x5A);

pub const GLYPH_OK: &str = "✓";
pub const GLYPH_WARN: &str = "⚠";
pub const GLYPH_ERROR: &str = "✗";

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";

/// The stream a human-facing line is about to be written to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// The single styling gate. Precedence, strongest first:
///
/// 1. `NO_COLOR` or `SEMA_NO_COLOR` set → never styled (even under force);
/// 2. `SEMA_FORCE_STYLE=1` → styled (visual-QA/test override only);
/// 3. otherwise: styled iff the *exact* target stream is a terminal.
///
/// Machine consumers therefore see today's bytes unchanged: a pipe is never
/// styled unless explicitly forced, and `NO_COLOR` always wins.
pub fn styled(stream: Stream) -> bool {
    if std::env::var_os("NO_COLOR").is_some() || std::env::var_os("SEMA_NO_COLOR").is_some() {
        return false;
    }
    if std::env::var_os("SEMA_FORCE_STYLE").is_some_and(|v| v == "1") {
        return true;
    }
    match stream {
        Stream::Stdout => std::io::stdout().is_terminal(),
        Stream::Stderr => std::io::stderr().is_terminal(),
    }
}

/// Wrap `text` in a truecolor foreground (and optional bold), then reset.
/// Returns `text` verbatim when `styled` is false.
pub fn paint(text: &str, color: Rgb, bold: bool, styled: bool) -> String {
    if !styled {
        return text.to_string();
    }
    let (r, g, b) = color;
    let weight = if bold { BOLD } else { "" };
    format!("{weight}\x1b[38;2;{r};{g};{b}m{text}{RESET}")
}

/// A human status line: verbatim when unstyled; a bold coloured glyph plus
/// the coloured text on a TTY.
pub fn status(glyph: &str, color: Rgb, plain: &str, styled: bool) -> String {
    if !styled {
        return plain.to_string();
    }
    format!(
        "{} {}",
        paint(glyph, color, true, true),
        paint(plain, color, false, true)
    )
}

/// Remove SGR escape sequences (`ESC [ … m`), the only escapes this CLI emits.
pub fn strip_sgr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next(); // consume '['
            for d in chars.by_ref() {
                if !d.is_ascii_digit() && d != ';' {
                    break; // final byte ('m' for SGR) consumed and dropped
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Visible width of a line once SGR sequences are stripped. Everything this
/// CLI renders (`█`, box drawing, status glyphs, ASCII) occupies one terminal
/// cell per char, so a char count is the exact column width — no dependency
/// needed.
pub fn visible_len(text: &str) -> usize {
    strip_sgr(text).chars().count()
}

/// Wrap `lines` in a rounded box (`╭─╮ │ ╰─╯`) with the border painted
/// `color`. Returns the lines verbatim when `styled` is false — piped output
/// carries no box at all.
pub fn boxed(lines: &[String], color: Rgb, styled: bool) -> Vec<String> {
    if !styled {
        return lines.to_vec();
    }
    let inner = lines.iter().map(|l| visible_len(l)).max().unwrap_or(0);
    let rule = "─".repeat(inner + 2);
    let bar = paint("│", color, false, true);
    let mut out = Vec::with_capacity(lines.len() + 2);
    out.push(paint(&format!("╭{rule}╮"), color, false, true));
    for line in lines {
        let pad = " ".repeat(inner - visible_len(line));
        out.push(format!("{bar} {line}{pad} {bar}"));
    }
    out.push(paint(&format!("╰{rule}╯"), color, false, true));
    out
}

/// Best-effort terminal width for centring the splash: honour `COLUMNS`,
/// else assume the classic 80 columns. Only ever consulted on a TTY.
pub fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|w| *w > 0)
        .unwrap_or(80)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paint_off_is_verbatim() {
        assert_eq!(paint("hello", ACCENT, true, false), "hello");
        assert_eq!(status(GLYPH_OK, OK, "[sema] fine", false), "[sema] fine");
    }

    #[test]
    fn paint_on_wraps_exact_truecolor_sgr() {
        assert_eq!(
            paint("hi", ACCENT, false, true),
            "\x1b[38;2;83;207;195mhi\x1b[0m"
        );
        assert_eq!(
            paint("hi", ERROR, true, true),
            "\x1b[1m\x1b[38;2;251;113;133mhi\x1b[0m"
        );
    }

    #[test]
    fn visible_len_ignores_sgr() {
        let styled = status(GLYPH_WARN, WARN, "3 warning(s)", true);
        assert_eq!(visible_len(&styled), "⚠ 3 warning(s)".chars().count());
        assert_eq!(strip_sgr(&styled), "⚠ 3 warning(s)");
        assert_eq!(visible_len("plain"), 5);
    }

    #[test]
    fn boxed_off_is_verbatim() {
        let lines = vec!["a".to_string(), "bb".to_string()];
        assert_eq!(boxed(&lines, LINE, false), lines);
    }

    #[test]
    fn boxed_on_frames_and_aligns() {
        let lines = vec!["a".to_string(), "bbb".to_string()];
        let out = boxed(&lines, LINE, true);
        assert_eq!(out.len(), 4);
        let widths: Vec<usize> = out.iter().map(|l| visible_len(l)).collect();
        assert!(widths.iter().all(|w| *w == widths[0]), "{widths:?}");
        assert!(strip_sgr(&out[0]).starts_with('╭') && strip_sgr(&out[0]).ends_with('╮'));
        assert!(strip_sgr(&out[3]).starts_with('╰') && strip_sgr(&out[3]).ends_with('╯'));
        assert!(strip_sgr(&out[1]).contains("a") && strip_sgr(&out[2]).contains("bbb"));
    }
}
