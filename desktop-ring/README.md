# Desktop Ring: look and feel

Super + R opens the ring. This page describes how it looks, moves and talks, so that
other desktop tools can feel like the same family. How to use and configure it is in
[docs/DESKTOP-RING.md](https://github.com/simonwinther/nixos-config/blob/main/docs/DESKTOP-RING.md)
of the NixOS repository.

The values come from the code in `.local/share/desktop-ring/ui/src/`. Change both together.

## The idea

- **Show the state instead of describing it.** Displays draws the real desk, the speaker
  gets more waves as it gets louder, and System carries the battery on its rim.
- **The accent color means "this one".** A filled sector is selected. A line is a level or
  marks what is in use. Red is only for problems and for what needs a second press.
- **Every action shows its key.** Numbers are in the sectors from the first moment, in every
  menu, and only hide in the search, where digits are text. The line below names only keys
  that do something right now.
- **Back is one step.** It returns to where you came from, with that entry still selected.
- **Nothing happens by accident.** A resting pointer, a held key or a double-click never
  chooses anything.
- **Things move from where they are.** A submenu unfolds from its sector and folds back
  into it. Nothing pops up or blinks.
- **Commands are shown word for word**, never paraphrased.
- **It feels instant.** The window stays loaded in the background, which takes about 30 MB
  of memory and no CPU.

## Parts

```
   ╭─────────────────────────────────────────╮
   │ Ryzen HD Audio Controller Analog Stereo │     facts, or the exact command
   ╰─────────────────────────────────────────╯
     ╭────────────────╮   ╭────────────────╮
     │      icon      │   │      65%       │       a level, or the selection's name
     │    Speakers    │   │    Speakers    │       what it is, or what choosing it does
     │     In use     │   │                │
     │ 2              │   │       ‹        │       the way back
     ╰────────────────╯   ╰────────────────╯
      sector and its key       center
   ╭─────────────────────────────────────────╮
   │  Esc Back    Scroll Volume    M Mute    │     the keys that work right now
   ╰─────────────────────────────────────────╯
```

- **Sectors** hold an icon, a label, a state and the number that chooses them. There are
  at most eight. Longer menus show seven and put the rest behind More.
- **The rim** of a sector shows a level (volume, battery, disk, rebuild) or a short mark
  for what is in use.
- **The center** shows the NixOS logo at the first level. Elsewhere it puts the selection
  into words, or shows a level as a large number inside a dial. A mark on its edge follows
  the selection.

## Color

Four colors come from the desktop's theme, `~/.local/state/desktop/theme/colors.toml`:
`background`, `foreground`, `accent` and `color1` for danger. Everything else is mixed
from them, so the ring fits every theme. **Ink** is the foreground moved 55% towards white
or black, whichever contrasts more with the background.

| Role | Color |
| --- | --- |
| Behind everything | The desktop, blurred, under 42% black |
| Surface | Background with 6.5% ink, 93% opaque, outlined in 10% ink |
| Center | Background with 3% ink, 95% opaque. Lighter while the pointer is on the way back |
| Selected | Solid accent. Text in background or ink, whichever is easier to read on it |
| Needs a second press | Solid danger, otherwise like selected |
| Icon and label | Ink |
| State | 66% ink, 90% when selected |
| Number | 70% ink, 90% when selected |
| Explanation in the center | 70% ink |
| Lines above and below | Background, 90% opaque. Facts in 85% ink |
| Keycap | 95% ink on 13% ink, its meaning in 72% ink |
| Level | Accent on a track of 16% ink. Muted in 35% ink, alarming in danger |
| Unavailable | Icon and text at 40%, with the reason as the state |

## Type

Adwaita Sans with digits of equal width, and monospace for commands.

| Size | Weight | For |
| --- | --- | --- |
| 31 | Bold | A level in the center |
| 24 | Bold | A number in place of an icon, such as a generation |
| 17 | Bold | The selection's name in the center |
| 14 | Semibold | Labels |
| 12 | Medium | Facts and errors |
| 12 | Normal | Explanations in the center |
| 11.5 | Normal | States |
| 11 | Semibold | Numbers in the sectors |
| 10.5 / 11 | Semibold / normal | Keycaps and what they do |

Text that is too long shrinks to 85%, then wraps to a second line, and is only then cut.

## Shape

Lengths are logical pixels at the default radius of 214 and scale with it.

| Part | Size |
| --- | --- |
| Gap between sectors | 5, equally wide from the center to the rim |
| Corners | 11 for sectors, 15 for the lines above and below, 5 for keycaps |
| Selected sector | Grows 6 outwards while the others stay in place |
| Center | 39% of the radius |
| Icons | 30, drawn as outlines on a 24-pixel grid, 1.7 thick on that grid, with round ends |
| Level on the rim | 3 thick, 7.5 from the edge, round ends |
| Mark on the center's edge | 2.6 thick |
| Dial in the center | 5 thick, three quarters of a circle, open at the bottom |
| Lines above and below | 30 high, their middle 36 from the rim |
| Shadow | Soft and black, 34% fading to nothing over 40, moved 5 down |

## Motion

One duration sets the pace: `animation_ms`, 140 by default. Zero turns motion off.

| What | How |
| --- | --- |
| Highlights, levels and marks | Glide, covering `1 − e^(−3.5·t/duration)` of the way, and can change course at any time |
| Opening | 1.3 × the duration, from 86% to full size, slowing down at the end |
| Submenus | 1.6 × the duration. The old text is gone after a third of the way and the new text starts at 45%, so they never overlap |
| Logo | 2.4 × the duration. Its six lambdas close like a shutter |
| Work in progress | A spinner turns in 0.9 s. The logo turns in 6 s while the system rebuilds |

Text never scales, and values that count up or down change in place without fading.

## Behavior

| Input | Effect |
| --- | --- |
| Esc, Backspace, right-click, the center | One step back. Closes at the first level |
| Super + R again, a click outside | Close from anywhere |
| Number, Enter, Space, click | Choose |
| Hold Super, move towards a sector, let go | Choose in one movement |
| Arrows, `H` `J` `K` `L`, Tab | Move |
| Scroll, `+` `-`, `M` | Change or mute the level |
| `/` and `,` | Search the ring, search nixpkgs |

- A new menu ignores the pointer until it has moved 6 pixels.
- Holding a key repeats moving and levels, never a choice. A second click within 250 ms in
  the same place does not count.
- Ending the session needs a second press. Esc or moving away withdraws the first.
- Choices that finish the job close the ring at once. Volume and Bluetooth stay open and
  show their progress in place.
- A new level shows immediately, and the request follows.
- An error takes the place of the keys for 5 seconds. Once the ring is closed it arrives as
  a notification.

## Words

- **Labels** are one or two words, with only the first capitalized: "Power mode".
- **States** say what is: "3 screens", "In use", "Unplugged", "2 days ago".
- **Explanations** say what choosing does, usually starting with a verb and without a
  period: "Open a shell with it".
- **Facts** are joined by a middle dot: "CPU 12% · Memory 36% · 52 °C".
- **Questions** repeat the action: "Restart?", then "Press again to confirm".
- **Errors** say what happened and what to try: "Headphones didn't answer. Is it on and
  nearby?"
- Use the name people use. "Speakers" is the label, the chip's name belongs in the facts.

## Made for NixOS

- The logo is a compass: one lambda points at the selection. During a rebuild it turns, and
  its sector counts the time against how long rebuilds usually take.
- Generations appear by number, with their age and commit message.
- The first line reads like a fetch: host, release, kernel and uptime.
- `,` tries a package without installing it.
- Every menu has an address for scripts and key bindings, such as `nixos/generations`, and
  own entries are declared in Nix.
- One joke, well hidden. Search for `btw`.

## In other tools

Keep the parts, even where the shape is different:

| In the ring | In a list, picker or bar |
| --- | --- |
| Sector | Row or module with an icon, a label and a state |
| Filled sector that grows | Filled row or pill. Neighbors stay in place |
| Rim | A line of the same thickness along the edge |
| Center | Preview or title that says what choosing does |
| Lines above and below | Facts on top, keycaps at the bottom |
| Unfolding | The next view grows out of what was chosen |

`motion.rs` stands alone, `paint.rs` only needs the theme and a rectangle, and the icons in
`icons.rs` are plain SVG paths. For GTK style sheets, the colors are:

```css
/* Use black instead of white in a light theme. */
@define-color ink mix(@foreground, white, 0.55);
@define-color surface alpha(mix(@background, @ink, 0.065), 0.93);

.panel    { background: @surface; color: @ink; border: 1px solid alpha(@ink, 0.1); border-radius: 11px; }
.selected { background: @accent; color: @background; } /* or @ink, if that reads better */
.state    { color: alpha(@ink, 0.66); font-size: 11.5px; }
.keycap   { background: alpha(@ink, 0.13); border-radius: 5px; font-size: 10.5px; font-weight: 600; }
```

A new tool belongs to the family when:

- it works with only the keyboard and with only the mouse,
- Esc goes back one step and the key that opened it closes it,
- every key it shows works and every state it shows is real,
- it is readable in a dark and in a light theme,
- it opens within 100 ms, rests without using the CPU and works without motion.
