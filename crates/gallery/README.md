# gallery

A tour of GPUI Kit components that runs as a gpui-hook overlay: buttons, inputs, toggles, sliders, selects, tabs, a virtualized list, live charts, progress, toasts and dialogs, plus a theme page that swaps the accent and text size live. It's a floating panel you can drag by its header and collapse to a single button, so the host stays usable around it.

Build it as an overlay DLL and load it like any other:

```sh
cargo xwin build --target x86_64-pc-windows-msvc -p gallery
```

That produces `gallery.dll`. Insert shows and hides it.

The same UI also runs as a native window, with no DirectX host, for working on the design:

```sh
cargo run -p gallery --bin preview
```

`PREVIEW_SECTION=charts` opens a section by name, and `PREVIEW_MODE=light` starts in the light theme.

The overlay wiring is in [`src/lib.rs`](src/lib.rs). It shows the three things every Kit overlay needs: `gpui_kit::init` in `setup`, `gpui_kit::assets::Assets` so the icons load, and a root from `transparent_root` in [`src/gallery.rs`](src/gallery.rs), which builds `Root::new(..).bg(transparent_black())`. Without that last one, Kit's `Root` paints the theme background over the whole window, so the overlay turns opaque and, under `Capture::Hover`, takes every mouse message from the host. The fonts (Hanken Grotesk, Bricolage Grotesque and Martian Mono) are embedded, under the SIL Open Font License; see `assets/fonts`. `DESIGN.md` records the design decisions.
