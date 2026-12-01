# <img src="assets/minuto.svg" width="32" alt=""> Minuto

A tiny desktop clock for Windows, written in Rust. It draws the clock from two small `.ini` files
and wakes up about once a minute.

![The light and dark variants](assets/preview.png)

- Stays on the desktop, behind your windows, and remains visible after Win+D.
- No taskbar or Alt+Tab entry, and it never takes the focus.
- **Double-click** switches between the dark and light variants. **Right-click** quits.
- One exe of about 180 KB. Its only direct dependency is the
  [`windows`](https://crates.io/crates/windows) crate.

Measured once, on one PC, over the 10 minutes after a fresh start: about 3 MB of private working set
and 0.03% of one core. Expect somewhat more memory after hours of use.

## Install

You need [Rust](https://rustup.rs) with the MSVC toolchain.

1. Copy the folder `example\Relogio` to your `Documents` folder.
2. Run `powershell -ExecutionPolicy Bypass -File release.ps1`.
3. Start `minuto.exe`.

## Make it yours

Edit `Escuro.ini` (dark) and `Claro.ini` (light), then restart Minuto. `EscalaX` and `EscalaY`
stretch the time, and `Cor` is the colour as red, green, blue, opacity.

The position on the screen (`POSITION`) and the folder (`skins_folder`) are in `src/main.rs`.

## What it reads

Two `.ini` files with the parts below. Everything else in them is ignored.

- Sections, `key=value`, full-line `;` comments, `#Variables#` and arithmetic in parentheses.
- `Measure=Time` with `%H`, `%M`, `%A`, `%B` and `%#d`, in English.
- `Meter=Image`: `SolidColor`, `W`, `H`.
- `Meter=String`: `MeasureName`, `X`, `Y`, `StringAlign=CenterCenter`, `FontFace`, `FontWeight`,
  `FontSize`, `FontColor`, `AntiAlias`, `TransformationMatrix`.

## Limits

- The text placement was fitted to the two example files. Other fonts or sizes may be slightly off.
- The position is fixed, and sizes do not scale with the display scaling.
- It looks for `Documents` in your user folder, so a `Documents` folder moved to OneDrive needs a
  change in `skins_folder`.
- Sleep and resume were only simulated, not tried on a PC that can sleep.

## License

[MIT](LICENSE)
