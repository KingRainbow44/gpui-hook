# Overlay Gallery design

Palette: blueprint, dark first. Radius: sharp (2 px, 4 px large). Density: regular. Layout: sidebar-document, since the gallery needs a sidebar of sections beside a content page.
Theme file: `themes/theme.json` (`Overlay Gallery Light`, `Overlay Gallery Dark`), loaded by `src/theme.rs`. Opens in dark.
Fonts: in `assets/fonts` with their `OFL.txt`, embedded with `include_bytes!`. Every weight the type uses ships.

## Task

- Primary task: try each GPUI Kit component inside a running host application.
- Object: one section of the gallery at a time.
- Actions that stay visible: section nav, collapse, drag handle.
- Keyboard path: Tab through header (arrow keys nudge the panel), nav tabs (Enter/Space), then the page.

## Shell

Layout: sidebar-document inside a floating 56.25 x 37.5 rem panel; the window around it paints nothing.
Panes: header 2.75 rem; sidebar 12 rem fixed; page takes the surplus and is the only scroller.
Primary action: per section, in the page. Collapsed state: one `Kit gallery` button at the panel origin.

## Signature

`mono-labels`: section kickers, group labels, nav group names, readouts and metadata in Martian Mono `text_xs` muted.
Not on buttons, dialog titles, body text or nav rows. Navigation has no icons.

## Type

UI face: Hanken Grotesk. Display: Bricolage Grotesque 700, only the section title. Mono: Martian Mono.
Text colours: foreground, muted_foreground, accent (via Kit). Weights: 400, 500/600, 700 display.

## Icons

Navigation: none. Icon-only buttons carry `accessibility_label` and a matching tooltip.

## Colour budget

Accent: primary button, nav selection border, ring, slider, progress, chart line. Swatches re-point those roles at runtime (`theme.rs`).
The preview backdrop (`src/bin/preview.rs`) stands in for host pixels and uses raw colours and a gradient on purpose.

## States

Empty list: text plus hint. Loading: button `loading`, spinner, skeleton. Disabled: buttons. Focus: Kit ring, and `focus_ring_style` on the custom nav rows, swatches and header.

## Squint test

1. Eye lands first on: the section title, then the accent primary button.
2. Accent fills: one primary per section, plus the nav selection border.
3. Distinct greys: three navy steps (ground, sidebar, raised).
4. Signature: every group label and kicker.
5. Layout without colour: sidebar plus page reads clearly.
6. Admin template: no; no card grid, no icons in nav, poster title.
7. Dark keeps the hierarchy: yes, and light (cyanotype) does too.
8. At minimum size: not seen.

## Two primaries

`buttons.rs` shows two primary buttons on purpose: the variant row shows Primary by definition, and the loading demo is a second decision area.
