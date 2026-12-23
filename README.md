# <img src="assets/minuto.svg" width="32" alt=""> Minuto

Tiny desktop widgets for Windows, written in Rust: a clock, a calendar, the weather, system bars, a
world clock and a countdown. Each one is drawn from a small `.ini` file, and Minuto only wakes up
when something it shows can change.

![The widgets, with the clock in its glass style](assets/preview.png)

- Stays on the desktop, behind your windows, and remains visible after Win+D.
- No taskbar or Alt+Tab entry. It never takes the focus, except while its menu is open.
- **Drag** a widget to move it. It snaps to the middle and edges of the screen and to the other
  widgets, unless you hold Shift.
- **Right-click** a widget for a small menu: lock the widgets where they are, change its style, turn
  widgets on or off, or quit.
- **The glass clock** (style `Vidro`) can also be changed from that menu: font, weight, size, colour,
  and how solid the glass is.
- **Shortcuts:** double-click goes to the next style, and Ctrl + click locks or unlocks. The widgets
  blink once when locked and twice when unlocked.
- Each widget is optional. A widget that is off costs nothing.
- One exe of about 330 KB. Its only direct dependency is the
  [`windows`](https://crates.io/crates/windows) crate.

Measured on one PC, each over the 10 minutes after a fresh start:

| Widgets on | Private working set | CPU |
|---|---|---|
| The clock only | 3 to 4 MB | about 0.01% of one core |
| All six | about 7 MB | about 0.3% of one core |

Expect somewhat more memory after hours of use. The glass clock takes about 25 ms to draw,
once a minute. The other clock styles take about 7 ms.

## Install

You need [Rust](https://rustup.rs) with the MSVC toolchain.

1. Copy the folder `example\Minuto` to your `Documents` folder.
2. Run `powershell -ExecutionPolicy Bypass -File release.ps1`.
3. Start `minuto.exe`.

## Make it yours

`Documents\Minuto\Minuto.ini` lists the widgets. Each section names a widget folder next to it:

```ini
[Relogio]
X=660
Y=175
Variant=Escuro.ini
```

`X` and `Y` are the top left corner in pixels, and `Variant` is the file it shows. `Active=0` turns a
widget off, and `Locked=1` stops it from moving. Minuto writes `X`, `Y`, `Variant` and `Locked`
itself, and reads the file when it starts. The menu does all of this too.

Each widget folder has one `.ini` file per style, here `Escuro.ini` (dark) and `Claro.ini` (light).
The clock also has `Vidro.ini` (glass). A new file in the folder is a new style. Edit them, then
restart Minuto:

- **Meteo:** set `Latitude`, `Longitude` and `Lugar` to your place. It is Lisbon now.
- **Contagem:** set `Data` (year-month-day) and `Evento`.
- **Mundo:** set the cities and their Windows time zones. `tzutil /l` lists the zone names.
- **Relogio:** `EscalaX` and `EscalaY` stretch the time in the dark and light styles. In `Vidro.ini`,
  `[Menu]` lists the choices the menu offers. Add your own fonts, colours or sizes there.
- **The others:** `Cor` is the colour as red, green, blue, opacity.

## What a widget file can use

- Sections, `key=value`, full-line `;` comments, `#Variables#` and arithmetic in parentheses.
- Measures, which give a value:
  - `Measure=Time`: `Format` with `%H`, `%#H` (no leading zero), `%M`, `%S`, `%A`, `%a` (short),
    `%B`, `%b` (short), `%Y` and `%#d`, in English.
    `TimeZone` shows another zone. A widget that shows `%S` is drawn every second.
  - `Measure=CPU`, `Measure=Memory`, and `Measure=Disk` with `Drive`: a percentage, sampled every
    `Update` seconds.
  - `Measure=Countdown`: the days until `Date`.
  - `Measure=Weather`: `Latitude`, `Longitude`, and `Format` with `%T` (temperature, °C) and `%I`
    (a symbol for the sky). It is fetched every `Update` seconds, 1800 by default.
- Meters, which draw:
  - `Meter=Image`: a rectangle, `X`, `Y`, `W`, `H`, `SolidColor`. Together they set the widget's
    size.
  - `Meter=String`: `MeasureName` and/or `Text` (where `%1` is the value), `X`, `Y`,
    `StringAlign` (`LeftCenter`, `CenterCenter` or `RightCenter`), `FontFace`, `FontWeight`,
    `FontSize`, `FontColor`, `AntiAlias`, `TransformationMatrix`. `Glass=1` draws
    see-through letters with a lit edge.
  - `Meter=Bar`: `MeasureName`, `X`, `Y`, `W`, `H`, `BarColor`, and `SolidColor` behind it.
  - `Meter=Calendar`: this month, from `X`, `Y`, with cells of `W` by `H`. Also the font keys,
    `TodayColor`, `TodayFontColor`, `WeekStart` (1 Monday, 0 Sunday) and `Days`.

- `[Menu]`, which adds choices to the right-click menu. Each key is one of the `[Variables]`, such as
  `Size=Small: 90 | Large: 190`. Picking one writes its value in the file. A font without the picked
  weight shows the nearest one it has.

Everything else in the files is ignored.

## Limits

- The text placement was fitted to the clock's two texts. Other fonts or sizes may be slightly off.
- Sizes do not scale with the display scaling.
- It looks for `Documents` in your user folder, so a `Documents` folder moved to OneDrive needs a
  change in `folder` in `src/main.rs`.
- Sleep and resume were only simulated, not tried on a PC that can sleep.

Weather data by [Open-Meteo](https://open-meteo.com), which needs no account or key.

## License

[MIT](LICENSE)
