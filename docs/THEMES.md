# Themes and overlay styles

FrameKit has two separate looks.

## Editor theme

**Settings → Appearance → Theme** changes FrameKit's own window: **Dark** (the default charcoal),
**Midnight** (pure black surfaces for OLED screens), **Graphite** (softer, lighter grays) and **Light**.
Below it, eight one-click accent colors, or any color through the swatch. The choice is saved in
`settings.json` as `editor_theme`. It applies immediately and is loaded before the window opens, so there is no
flash of another theme.

The canvas always stays dark, in every theme: it stands in for a game frame, and overlay text is light.

## Overlay style

**Profile menu → Overlay style…** recolors the whole current profile in one step:
**FrameKit**, **Neon**, **Minimal**, **Terminal** (also switches text to a monospace font), **Sunset**,
**Ice** and **Paper** (light cards, dark text).

A style recolors by role, so any layout keeps its structure:

- card and nested-box backgrounds and borders,
- bright text, labels and dim text,
- progress, gauge, bar and graph colors, matched in order of first appearance, so a card that shows GPU in
  green and CPU in blue keeps two distinct colors,
- tracks and graph grid lines.

It never changes layout, sizes, fonts (except Terminal), images, boxes you left transparent, or **threshold
colors** (a "red above 80 °C" rule stays red). On the light Paper style a pale threshold color (yellow) is hard to read, so adjust such rules by hand there. Styles also set the card opacity, so a more transparent card (Minimal layout) becomes the style's card. It is a single undo step: **Ctrl+Z** restores the profile
exactly. Restyling an already styled profile, or switching between styles, is stable.

## UI size

**Settings → Appearance → Size** scales the editor's controls and text from 85 % to 150 %. It never changes
the canvas (its size is the zoom) or the overlay. Handy on 4K screens or from the sofa.

## Previewing a style

Hover a style in **Overlay style…** to see it on the canvas. Nothing is applied until you click.

## Other quality-of-life

- **Ctrl+K** (or the magnifier in the status bar) opens the command palette: type a few letters to run any
  action, add a widget, switch profile, restyle, change theme or UI size. Arrow keys and Enter, or click.
  Initials work too ("gc" finds "GPU card").
- **F1** (or the keyboard button in the status bar) lists every keyboard shortcut.
- FrameKit reopens its window where you left it, including maximized, and recenters if that monitor is gone.
- Deleting a profile asks first; **Settings → Reset** restores default settings and keeps your profiles.
