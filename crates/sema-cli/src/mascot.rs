//! The Cortex gizmo — the 8-bit green monster mascot and the SEMA wordmark.
//!
//! Pixel grid and block font ported verbatim from the first-party Cortex
//! splash (`src/cortex_cli/code/splash.py` in the monorepo): a static
//! centre-gaze frame only, no animation. Each pixel renders as the two-cell
//! `██` so pixels look square; S/M/A glyphs are new 4-wide designs matching
//! the Cortex letterforms (E is the Cortex original).

use crate::style::{self, Rgb};

/// The mascot, one char per pixel: `G` body, `D` dark outline, `W` eye,
/// `K` pupil, `M` mouth, space transparent. Rows 4/5 are the centre gaze
/// (`WWW` over `WKW`) from the animated Cortex original.
const GRID: [&str; 10] = [
    "   DD    DD   ",
    "   DD    DD   ",
    "  DGGGGGGGGD  ",
    " DGGGGGGGGGGD ",
    " DGWWWGGWWWGD ",
    " DGWKWGGWKWGD ",
    " DGGGGGGGGGGD ",
    " DGGGMMMMGGGD ",
    "  DGGGGGGGGD  ",
    "   DD    DD   ",
];

/// Per-pixel glyph and colour. Colours match the Cortex original; the eyes and
/// mouth additionally use distinct GLYPHS so the face reads even where colour
/// is unavailable (NO_COLOR terminals, SGR-stripped logs): the sclera is the
/// light shade `░░`, the pupil the solid `██`, and the mouth `▄▄` — a dark
/// pupil inside a light 3×2 eye is legible in pure monochrome, while on a
/// truecolor terminal the white sclera and near-black pupil keep the Cortex
/// look.
fn pixel(ch: char) -> Option<(&'static str, Rgb)> {
    match ch {
        'G' => Some(("██", style::MONSTER)),
        'D' => Some(("██", style::MONSTER_DARK)),
        'W' => Some(("░░", style::TEXT)),
        'K' => Some(("██", style::BG)),
        'M' => Some(("▄▄", style::BG)),
        _ => None,
    }
}

/// The mascot as terminal lines, each pixel two cells wide.
pub fn mascot_lines(styled: bool) -> Vec<String> {
    GRID.iter()
        .map(|row| {
            let mut out = String::new();
            for ch in row.chars() {
                match pixel(ch) {
                    Some((glyph, color)) => {
                        out.push_str(&style::paint(glyph, color, false, styled))
                    }
                    None => out.push_str("  "),
                }
            }
            out
        })
        .collect()
}

/// Base render by the pinned txm 0.1.4 (`latex.render`) from
/// `\sum_{i=0}^{n} \frac{x^i}{i!} = e^x`, with the sigma body hand-completed:
/// txm's compact form folds both diagonal strokes into a single `❯` vertex,
/// so the top and bottom bars never visually close — here the glyph carries
/// its full `╲`/`╱` strokes. Embedded statically: a cosmetic flourish must
/// never invoke the renderer on the help path, so it can never fail there or
/// perturb byte-stability gates. Rows keep one uniform width (trailing spaces
/// included) so per-line centring cannot scramble the block's alignment.
const SPLASH_EQUATION: [&str; 6] = [
    "n               ",
    "━━━┓            ",
    " ╲      xⁱ      ",
    " ╱     ──── = eˣ",
    "━━━┛    i!      ",
    "mut i = 0           ",
];

/// Single-line flourish for the compact usage header (same provenance).
const USAGE_EQUATION: &str = "E = mc²";

/// Minimal 5-row block font, 4-wide glyphs (`#` → `█`). E is Cortex's glyph;
/// S, M, and A are designed to match its chunky square style.
fn glyph(ch: char) -> [&'static str; 5] {
    match ch {
        'S' => ["####", "#   ", "####", "   #", "####"],
        'E' => ["####", "#   ", "### ", "#   ", "####"],
        'M' => ["#  #", "####", "####", "#  #", "#  #"],
        'A' => [" ## ", "#  #", "####", "#  #", "#  #"],
        _ => ["    "; 5],
    }
}

/// Render `text` in the 5-row block font, coloured bold.
pub fn wordmark(text: &str, color: Rgb, styled: bool) -> Vec<String> {
    let mut rows = vec![String::new(); 5];
    for ch in text.chars() {
        let g = glyph(ch.to_ascii_uppercase());
        for (i, row) in rows.iter_mut().enumerate() {
            row.push_str(&g[i].replace('#', "█"));
            row.push(' ');
        }
    }
    rows.iter()
        .map(|row| style::paint(row, color, true, styled))
        .collect()
}

/// Compose the centred splash banner: one combined block with the gizmo on
/// the left and the SEMA wordmark, tagline, rendered equation, and version in
/// a right-hand column beside it. Pure; the caller gates printing.
pub fn splash_lines(version: &str, styled: bool) -> Vec<String> {
    let mascot = mascot_lines(styled);
    let mut right: Vec<String> = wordmark("SEMA", style::ACCENT, styled);
    right.push(style::paint(
        "· S E M A ·  neurosymbolic language",
        style::ACCENT2,
        true,
        styled,
    ));
    right.push(String::new());
    for row in SPLASH_EQUATION {
        right.push(style::paint(row, style::ACCENT2, false, styled));
    }
    right.push(String::new());
    right.push(style::paint(
        &format!("v{version}"),
        style::MUTED,
        false,
        styled,
    ));
    // One canvas: the taller column sets the height; the mascot is vertically
    // centred beside the text column, its 28-cell width kept as a fixed left
    // gutter so the composition cannot shear.
    let height = mascot.len().max(right.len());
    let mascot_top = (height - mascot.len()) / 2;
    let blank_gutter = " ".repeat(28);
    let mut blocks = Vec::with_capacity(height);
    for row in 0..height {
        let left = row
            .checked_sub(mascot_top)
            .and_then(|i| mascot.get(i).cloned())
            .unwrap_or_else(|| blank_gutter.clone());
        let text = right.get(row).map(String::as_str).unwrap_or("");
        blocks.push(format!("{left}   {text}"));
    }
    // Per-line centring would shear a block of unequal widths: right-pad every
    // line to the widest so each receives the identical left pad.
    let width = blocks
        .iter()
        .map(|l| style::visible_len(l))
        .max()
        .unwrap_or(0);
    for line in &mut blocks {
        let pad = width - style::visible_len(line);
        line.push_str(&" ".repeat(pad));
    }
    center(&blocks, style::terminal_width())
}

/// The small inline usage header: the mascot with the toolchain name and
/// version set beside its face, closed by a rule in the Cortex border colour.
pub fn usage_header(version: &str, styled: bool) -> Vec<String> {
    let mut lines = mascot_lines(styled);
    let name = format!(
        "   {} {}",
        style::paint("sema", style::ACCENT, true, styled),
        style::paint("— neurosymbolic language", style::ACCENT2, false, styled),
    );
    let ver = format!(
        "   {}",
        style::paint(&format!("v{version}"), style::MUTED, false, styled)
    );
    lines[3].push_str(&name);
    lines[5].push_str(&ver);
    lines[7].push_str(&format!(
        "   {}",
        style::paint(USAGE_EQUATION, style::MUTED, false, styled)
    ));
    let width = lines
        .iter()
        .map(|l| style::visible_len(l))
        .max()
        .unwrap_or(0);
    lines.push(style::paint(&"─".repeat(width), style::LINE, false, styled));
    lines
}

fn center(lines: &[String], width: usize) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            if line.is_empty() {
                return String::new();
            }
            let pad = width.saturating_sub(style::visible_len(line)) / 2;
            format!("{}{}", " ".repeat(pad), line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mascot_is_ten_rows_of_two_cell_pixels() {
        let lines = mascot_lines(false);
        assert_eq!(lines.len(), 10);
        for line in &lines {
            // 14 pixels × 2 cells: the square-pixel invariant.
            assert_eq!(style::visible_len(line), 28, "{line:?}");
        }
        let styled = mascot_lines(true);
        assert_eq!(styled.len(), 10);
        for line in &styled {
            assert_eq!(style::visible_len(line), 28);
        }
    }

    #[test]
    fn face_reads_without_color() {
        // Sclera, pupil, and mouth carry distinct glyphs, not colour alone, so
        // the face survives NO_COLOR terminals and SGR-stripped logs: a solid
        // pupil inside a light-shade 3x2 eye reads in pure monochrome.
        let lines = mascot_lines(false);
        assert!(
            lines[4].contains("░░░░░░"),
            "sclera missing: {:?}",
            lines[4]
        );
        assert!(lines[5].contains("░░██░░"), "pupil missing: {:?}", lines[5]);
        assert!(lines[7].contains("▄▄"), "mouth missing: {:?}", lines[7]);
    }

    #[test]
    fn wordmark_is_five_uniform_rows() {
        let rows = wordmark("SEMA", style::ACCENT, false);
        assert_eq!(rows.len(), 5);
        // Four 4-wide glyphs, each followed by one space.
        for row in &rows {
            assert_eq!(style::visible_len(row), 20, "{row:?}");
        }
        // Distinct letterforms: S and E must differ, as must M and A.
        assert_ne!(glyph('S'), glyph('E'));
        assert_ne!(glyph('M'), glyph('A'));
    }

    #[test]
    fn splash_is_one_combined_banner() {
        let text = splash_lines("9.9.9", true).join("\n");
        assert!(text.contains("v9.9.9"));
        let flat = style::strip_sgr(&text);
        assert!(flat.contains("· S E M A ·  neurosymbolic language"));
        assert!(flat.contains("──── = eˣ"), "equation block missing");
        assert!(flat.contains("i = 0"), "sigma lower bound missing");
        // The sigma body is closed: both diagonal strokes between its bars.
        assert!(
            flat.contains('╲') && flat.contains('╱'),
            "sigma diagonals missing"
        );
        // Combined layout: the mascot's mouth row shares a line with the
        // equation numerator — one banner, not two stacked blocks.
        assert!(
            flat.lines().any(|l| l.contains("▄▄") && l.contains("xⁱ")),
            "mascot and equation are not side by side"
        );
        // Uniform right-padding: every line carries the identical centring pad.
        let styled = splash_lines("9.9.9", true);
        let widths: Vec<usize> = styled.iter().map(|l| style::visible_len(l)).collect();
        assert!(widths.windows(2).all(|w| w[0] == w[1]), "{widths:?}");
    }

    #[test]
    fn usage_header_annotates_and_rules_off() {
        let lines = usage_header("1.2.3", true);
        assert_eq!(lines.len(), 11);
        let flat = style::strip_sgr(&lines.join("\n"));
        assert!(flat.contains("sema — neurosymbolic language"));
        assert!(flat.contains("v1.2.3"));
        assert!(flat.contains("E = mc²"), "usage equation flourish missing");
        assert!(flat.ends_with('─'));
    }
}
