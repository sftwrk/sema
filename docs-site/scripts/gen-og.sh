#!/usr/bin/env bash
# Rasterize the Open Graph link-preview card (src/assets/og.svg → public/og.png, 1200×630).
# Referenced by astro.config.mjs `head` as og:image / twitter:image. Re-run after editing og.svg.
#
# Needs an SVG rasterizer: rsvg-convert (librsvg) preferred, else inkscape.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src="$here/src/assets/og.svg"
out="$here/public/og.png"

if command -v rsvg-convert >/dev/null 2>&1; then
  rsvg-convert -w 1200 -h 630 "$src" -o "$out"
elif command -v inkscape >/dev/null 2>&1; then
  inkscape "$src" --export-type=png --export-filename="$out" -w 1200 -h 630
else
  echo "need rsvg-convert or inkscape to rasterize og.svg" >&2; exit 1
fi
echo "wrote $out ($(file -b "$out"))"
