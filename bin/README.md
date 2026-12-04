# Formula plotter

`plot` is a Rust/GTK4 replacement for the Python formula plotter. It plots
functions of `x`, with the same formula and `-r`/`--range` arguments:

```sh
plot 'sin(x), cos(x)'
plot 'y = 2x + 1' -r -5 5
plot 'x^2, sqrt(abs(x)), 3'
plot 'clip(x, -1, 1), where(x < 0, 0, x)'
```

Quote formulas so the shell passes parentheses and operators literally.
Arguments are joined with spaces, preserving the original multi-argument
invocation. Commas between formulas separate curves; commas inside function
calls stay in that function. The default x range is -10 to 10 and the initial
y range is -20 to 20, using 2000 samples per curve.

The window includes an editable formula field. Drag the graph to pan, scroll
to zoom around the pointer, and use Reset, Home, or a double-click to restore
the initial ranges. `+`/`-` zoom, arrow keys pan, Fit Y adjusts the vertical
range, and Escape closes the window. Invalid formulas appear above the graph;
valid curves still render. Undefined values and poles produce gaps.

Use Save or Ctrl+S for PNG, SVG, or PDF. Exports also work without a display:

```sh
plot 'sin(x), x^2' --output graph.png
plot 'sin(x), x^2' --output graph.svg
plot 'sin(x), x^2' --output graph.pdf
plot 'sin(x)' --width 1600 --height 1000 --output graph.png
```

PNG dimensions are pixels. SVG and PDF retain vector curves and text; PDF
uses 100 pixels per inch, so the default 1000×600 canvas is a 10×6-inch page.
Exports replace the requested file atomically after rendering succeeds.

The expression parser supports `+`, `-`, `*`, `/`, `//`, `%`, `^`, `**`,
comparisons, logical operators, parentheses, scientific notation, and implicit
multiplication (`2x`, `2(x+1)`). Constants include `pi`, `e`, `tau`, `inf`, and
`nan`. A formula evaluates one scalar y for each x; up to 16 curves can be shown.
Common elementwise functions include:

- Trigonometry: `sin`, `cos`, `tan`, `arcsin`, `arccos`, `arctan`, `arctan2`,
  hyperbolic functions and inverses, `degrees`, `radians`, and `sinc`.
- Powers and logs: `sqrt`, `cbrt`, `square`, `power`, `exp`, `exp2`, `expm1`,
  `log`/`ln`, `log2`, `log10`, and `log1p`.
- Selection and rounding: `abs`, `sign`, `minimum`, `maximum`, `clip`, `where`,
  `floor`, `ceil`, `trunc`, `rint`, `round`, and `around`.
- Other helpers: `hypot`, `mod`, `remainder`, `fmod`, `heaviside`, `isfinite`,
  `isnan`, `isinf`, and `logical_and`/`logical_or`/`logical_xor`/`logical_not`.

Standard inverse-function aliases (`asin`, `atan`, etc.) and `np.`/`numpy.`
prefixes are accepted. `minimum(x, 2)` is an elementwise comparison;
`min(x, 2)` and `max(x, 2)` are scalar aliases. Python array constructors,
indexing, imports, and arbitrary Python expressions are outside this interface.

## Build and install

Run `stow bin` and `plot-build` from this checkout on each PC. Building needs
Rust/Cargo 1.88+, a C compiler, pkg-config, GTK4 4.8+, and Cairo with its PDF
backend (standard Arch GTK4/Cairo packages). The runtime needs GTK4/Cairo;
NumPy, Matplotlib, and Python are no longer required by `plot`.

Source is in `bin/.local/share/plot`. The launchers are in `bin/.local/bin`.
Builds require the committed `Cargo.lock`; only build files and the native
executable stay in `${XDG_CACHE_HOME:-~/.cache}/plot`. Rebuild after source
changes with `plot-build`; `plot-build --check` also runs formatting, Clippy,
unit tests, and headless command-line/export tests.

The GTK window draws with the same scene used by exports. The drawing API is
[GTK's DrawingArea](https://gtk-rs.org/gtk4-rs/stable/0.9/docs/gtk4/struct.DrawingArea.html);
PDF output uses [Cairo PDF surfaces](https://www.cairographics.org/manual/cairo-PDF-Surfaces.html).

## Gaming mode

`gamer-mode on` temporarily stops the desktop bar, search/clipboard providers,
wallpaper daemon, break reminders and Taildrop receiver when they are running.
It also stops the managed background Chromium service if Hyprland confirms that
no Chromium windows are open. `gamer-mode on --close-browser` explicitly permits
closing that service with open browser windows: save browser work first.
Apps launched outside the managed browser service remain yours to close.

`gamer-mode off` restores only services that were running before entry.
`gamer-mode status` lists the stopped services. The desktop Trigger → Toggle →
Gaming mode entry uses `gamer-mode toggle --keep-menu`, keeping the bar and search
available so the same menu can turn gaming mode off again. This menu action
preserves open browser windows. The bar and its app launcher are unavailable during gaming mode. Keep a terminal
open to run `gamer-mode off`. Shortcuts that explicitly start services can bring
them back; avoid those while gaming. A reboot also clears the mode. If restoration fails,
run `off` again; the remaining state is retained for retries.

On installed NixOS hosts, the toggle also stops Tailscale, idle Docker (including
its container daemon), printing and the idle firmware updater. Docker stays on
if containers are running or cannot be inspected. Printing stays on with queued
jobs; firmware services stay on during a refresh or when the updater is busy.
Temporary systemd conditions prevent socket, timer and D-Bus activation while
gaming. Turning the mode off removes these guards and restores only previously
active units. The printer applet is also stopped and restored. Existing gaming
sessions can include newly installed system support by running `gamer-mode on`.
Stopping Tailscale disconnects tailnet access for the duration of gaming mode.

Sound, keyboard input, ordinary networking, locking and notifications stay available.
Open editors, terminals, Discord, Steam and games are preserved. No applications
are frozen (freezing does not release their RAM), no caches are flushed, and no
other system services or CPU power settings are changed. Linux automatically reclaims
filesystem cache when games need memory; the command reports **available** RAM,
including reclaimable cache. Savings depend on what was running.

The launcher is deployed on both NixOS hosts through the shared Home Manager
Stow manifest, with Python and systemd supplied by the workstation configuration.
On other distributions use the `bin` Stow package with Python 3 and systemd.
