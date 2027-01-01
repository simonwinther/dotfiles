# Plot

Functions, vectors and matrices, drawn while you type. A native Rust and GTK 4 program in
the look of the [Desktop Ring](../desktop-ring/README.md), with the desktop's colors.

## From the launcher

**Super + Space**, then `plot` and a formula:

```
plot sin(x)/x
plot A = [2, 1; 1, 3], v = (1, 1), A v
```

The graph appears in the launcher as you type. **Enter** or a click opens it in the program,
**Ctrl + O** also copies the picture, and **?** shows examples. `plot` without a formula
shows the sheet you worked on last.

## In the window

Type anywhere to start a formula and press **Enter** to finish it. Letters that mean nothing
yet become sliders. **Space** or a right click opens a ring with everything that makes sense
for the selected line: derivative, area, tangent or zeros of a function, determinant,
inverse or eigenvectors of a matrix, length or components of a vector, a solution of a
differential equation.

**Shift + click** selects more lines, in the graph or in the list, and the ring then offers
what they make together: where curves or surfaces meet and the area between two curves, the
sum or composition of functions, a triangle, a circle or a fit through points, a combination
of vectors with sliders, or a matrix applied to a vector, a point or a whole curve.

| Key | What it does |
| --- | --- |
| Space | Actions. 1–8 choose, as in the Desktop Ring |
| ↑ ↓, Enter, Delete | Select, edit, remove |
| Ctrl + ↑ ↓, Ctrl + A | Select the next line as well, select all |
| ← → | Move a slider |
| Tab | Complete a name, or change between 2D and 3D |
| Shift + arrows, Home | Move or turn the view, reset it |
| Ctrl + 0, Ctrl + and − | Fit everything, zoom |
| Ctrl + Z, Ctrl + Shift + Z | Undo, redo |
| Ctrl + C, V, D, H | Copy, paste, duplicate, hide |
| Ctrl + S | Export as PNG, SVG, PDF or sheet |
| Ctrl + N, Ctrl + O | New sheet, open a sheet |
| ? | Examples, all keys and every function, with search |
| Esc | One step back, and close at last |

With the pointer:

- Drag points, the tips of vectors and the columns of a matrix. They snap to the grid, and
  everything that depends on them follows.
- Drag the graph to move or turn it. The wheel zooms, with Shift only along x and with Ctrl
  only along y. Two fingers move and a pinch zooms.
- Hold the pointer over a curve to read its values. It catches zeros, extremes and
  intersections. In a system of differential equations it names the places of rest, such as
  a saddle or a center.
- Right-click the place that you mean. A new point and the tip of a new vector go there, and
  a tangent touches the curve there. With a differential equation selected, Space starts its
  solution under the pointer.
- Hold the right button and flick to choose from the ring in one movement.

Every sheet is saved while you work, so closing never asks. `plot` opens the last one again.

## What to write

| | |
| --- | --- |
| Functions | `x^2 - 3`, `f(x) = sin(x)/x`, `f'(x)`, `x^2 {0 < x < 2}`, `-x if x < 0 else x^2` |
| Curves and regions | `x^2 + y^2 = 9`, `y > x`, `r = 1 + cos(θ)`, `(3 cos(t), 2 sin(2t))` |
| Points and vectors | `P = (1, 2)`, `v = (3, 1)`, `u + 2v`, `dot(u, v)`, `proj(u, v)`, `vector(P, Q)` |
| Matrices | `A = [1, 2; 3, 4]`, `A v`, `A^-1`, `Aᵀ`, `det(A)`, `det(A - x I)`, `eigenvectors(A)`, `rref(A)`, `svd(A)` |
| Equations | `solve(A, b)`, `solve(x + y = 3, x - y = 1)`, `roots(f)`, `intersect(f, g)` |
| Calculus | `diff(f)`, `integral(f, 0, 1)`, `area(f, g)`, `tangent(f, a)`, `taylor(f, 0, 5)`, `limit(f, 0)` |
| Fields | `[-y, x]`, `grad(x^2 + y^2)`, `divergence(F)`, `curl(F)` |
| Differential equations | `y' = x - y`, `x' = A x`, `x' = y, y' = -sin(x)`, `ode(x - y, P)`, `ode(A, P)` |
| Space | `z = sin(x) cos(y)`, `(1, 2, 3)`, `x^2 + y^2 + z^2 = 4`, `plane(A, B, C)`, `sphere(P, 2)`, `intersect(z = x y, z = 1)` |
| Data | `{(1, 1), (2, 3), (3, 4)}`, `fit(d, 1)`, `mean(d)`, `histogram(d, 10)` |
| Sliders | `a = 2`, or `a = 0..5` to choose the ends |

Lowercase names with coordinates are vectors, uppercase ones are points. GeoGebra's commands
such as `Derivative(f)`, `Intersect(f, g)` and `Curve(cos(t), sin(t), t, 0, 2pi)` work as
well, and so do NumPy spellings such as `np.sin`, `**`, `where` and `clip`. Results stay exact
where they can: `sin(pi/4)` is √2/2. Complex numbers are not supported.

## In the terminal

```sh
plot 'sin(x)' 'cos(x)' -r -5 5
plot 'A = [2, 1; 1, 3], det(A)' -o matrix.svg
plot 'z = x^2 - y^2' -o surface.png --width 1600 --height 1000 --scale 2
plot sheet.plot
```

`-o` writes a PNG, SVG or PDF without opening a window, `--paper` puts it on white, and
`--bare` leaves out the formulas. Results go to standard output, problems to standard error.

## How it works

| Part | What it holds |
| --- | --- |
| `core` | The mathematics, without any window: parser, symbolic formulas, sampling, 3D |
| `ui` | The window, the pictures, the command line and the launcher's helper |

- Formulas become a shared graph of numbers and symbols, then a short program that computes
  many positions at once. Derivatives and most integrals are symbolic.
- Drawing runs on its own thread. A formula that takes too long is stopped and says so, while
  the window stays usable.
- Surfaces are drawn on the processor, so they need no graphics driver.
- The launcher's service starts `plot --previews` with the first formula. That process
  answers everything typed in a row and leaves after 20 seconds without work. Nothing stays
  in memory.
- Colors come from `~/.local/state/desktop/theme/colors.toml` and change with the theme.
  Curves use the theme's own colors, adjusted until they are easy to tell apart.
- The last 40 sheets are in `~/.local/state/plot`. They are plain JSON.

## Build

NixOS builds it with the configuration ([pkgs/plot.nix](https://github.com/simonwinther/nixos-config/blob/main/pkgs/plot.nix)).
Elsewhere, run `stow plot` and `plot-build` from this folder. That needs Rust 1.88, a C
compiler, pkg-config and GTK 4.14. The result goes to `~/.cache/plot`, and
`plot-build --check` also runs formatting, Clippy and all tests.
