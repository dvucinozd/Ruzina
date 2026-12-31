#!/bin/sh
# Draws the page rail's icons (26 px) and the Beat FX page's (28 px, `fx-*`), white on
# transparent; Slint colours them (colorize). Run it from anywhere, with ImageMagick:
# sh make.sh
set -e
cd "$(dirname "$0")"
# name, size, stroke width, shapes in a 24 x 24 box
draw() {
    printf '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="%s" stroke-linecap="round" stroke-linejoin="round">%s</svg>' "$3" "$4" |
        convert -background none -density 768 svg:- -resize "$2x$2" -strip "PNG32:$1.png"
}
draw overview 26 2.2 '<path d="M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4"/>'
draw library 26 2.2 '<path d="M8 6h13M8 12h13M8 18h13"/><circle cx="4" cy="6" r="1.2" fill="#fff"/><circle cx="4" cy="12" r="1.2" fill="#fff"/><circle cx="4" cy="18" r="1.2" fill="#fff"/>'
draw cues 26 2 '<rect x="3" y="3" width="7.4" height="7.4" rx="1.5"/><rect x="13.6" y="3" width="7.4" height="7.4" rx="1.5"/><rect x="3" y="13.6" width="7.4" height="7.4" rx="1.5"/><rect x="13.6" y="13.6" width="7.4" height="7.4" rx="1.5"/>'
# The owner chose the gear for Beat FX and the faders for Settings (2026-12-31).
# A gear: eight teeth around a ring, and its hub.
draw fx 26 2 '<circle cx="12" cy="12" r="3"/><circle cx="12" cy="12" r="7.2"/><path d="M12 2v2.4M12 19.6v2.4M2 12h2.4M19.6 12h2.4M4.93 4.93l1.7 1.7M17.37 17.37l1.7 1.7M4.93 19.07l1.7-1.7M17.37 6.63l1.7-1.7" stroke-width="3"/>'
draw settings 26 2.2 '<path d="M6 4v16M12 4v16M18 4v16"/><rect x="4" y="8" width="4" height="3" fill="#fff"/><rect x="10" y="13" width="4" height="3" fill="#fff"/><rect x="16" y="7" width="4" height="3" fill="#fff"/>'
draw fx-filter 28 2 '<path d="M3 17h6l4-10h8"/><circle cx="13" cy="7" r="2" fill="#fff"/>'
draw fx-echo 28 2.2 '<path d="M4 12a8 8 0 0 1 8-8M7 12a5 5 0 0 1 5-5M17 12a5 5 0 0 1-5 5M20 12a8 8 0 0 1-8 8"/><circle cx="12" cy="12" r="2" fill="#fff"/>'
draw fx-flanger 28 2 '<path d="M2 11c2.5-5 5-5 7.5 0s5 5 7.5 0 3.5-3 5 0"/><path d="M2 16c2.5-5 5-5 7.5 0s5 5 7.5 0" opacity="0.5"/>'
draw fx-delay 28 2 '<rect x="3" y="8" width="4" height="8" rx="1"/><rect x="10" y="6" width="4" height="12" rx="1" opacity="0.75"/><rect x="17" y="10" width="4" height="4" rx="1" opacity="0.5"/>'
