# Logo and color

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img alt="The Hypercube logo: a turned white sheet in a cyan cube, and the name" src="assets/logo.svg" width="520">
</picture>

A hypercube is usually drawn as a small square inside a big one, with the corners joined. In the logo the
small square is a sheet of paper, turned by 15 degrees: a page in a turning cube. The big square is the icon
itself. The name is drawn for the logo, with straight strokes and 45 degree corners; it is not a font.

## Files

| Use | File |
|---|---|
| Icon | [`crates/hc-app/icons/hypercube.svg`](../crates/hc-app/icons/hypercube.svg) |
| Icon and name, on light ground | [`docs/assets/logo.svg`](assets/logo.svg) |
| Icon and name, on dark ground | [`docs/assets/logo-dark.svg`](assets/logo-dark.svg) |
| One color: stamps, engraving, one-color print | [`docs/assets/icon-one-colour.svg`](assets/icon-one-colour.svg) |
| The name alone | [`crates/hc-app/icons/name.svg`](../crates/hc-app/icons/name.svg) |

`python3 tools/make-icons.py` draws the icon in every size for Windows, Android and Mac. Change the numbers
at its top, not the pictures. Icons of 24 pixels and less get a slightly bigger sheet.

## Color

| Name | Value | Where |
|---|---|---|
| Bright cyan | `#03D7E4` | Top of the cube; buttons and switches in dark mode, with words in ink |
| Cyan | `#049BAC` | Right side of the cube |
| Petrol | `#006A7C` | Left side of the cube, ground of the Android icon |
| Deep petrol | `#014A59` | Bottom of the cube |
| Action cyan | `#04798B` | Buttons in light mode, with white words; frames and selections on a page in both modes |
| Ink | `#00171F` | The name on light ground, words on bright cyan |

In the app, take colors from `Theme` in [`theme.slint`](../crates/hc-app/ui/theme.slint), never as fixed values:
`accent` with `on-accent` for what is filled, `link` for words and icons, `accent-tint` for what is picked, and
`mark` for anything drawn on a page, a slide, a sheet or a photo. Paper stays white in dark mode, so bright
cyan would not be seen there. A test checks that each of them can be read (4.5 to 1 or better).

Word blue, Excel green and PowerPoint orange stay on the marks of those files, and red, orange and green keep
their meaning: error, warning, done.

## Use

- Leave room around the logo: at least the width of the letter H in the name.
- Not smaller than 16 pixels for the icon, and 120 pixels wide with the name.
- Do not turn it, stretch it, recolor it, add a shadow, or cut the sheet out of the cube.
