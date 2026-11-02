# Drift Design Tokens — v1 (draft for approval)

Single source of truth for the browser chrome. `src/ui/theme.rs` mirrors this file 1:1;
the Figma library uses the same names. All sizes are in DIPs (1 dip = 1/96 inch).

## 1. Brand

| Token | Value | Notes |
|---|---|---|
| `brand.name` | Drift | Wordmark set in Segoe UI Variable Display Semibold, tracking −1 % |
| `brand.primary` | `#0F9D9A` (Drift Teal) | Logo, first-run, marketing. Calm, "flowing water" |
| `brand.primary.dark` | `#2CC5C0` | Same hue lifted for dark surfaces |
| `brand.secondary` | `#3B6CF6` (Current Blue) | Gradient partner in the logo only |

**Logo concept — "the drift line":** a single continuous stroke that starts as a straight line and bends into
a soft wave, inside a rounded square (radius 22 % of size). Teal → blue gradient on the stroke at ≥ 32 px;
solid teal at 16–24 px; must read at 16 px.

## 2. Color (semantic)

Accent follows the **Windows accent color** by default (`accent.*`); users can switch to Drift Teal.

### Light

| Token | Value | Use |
|---|---|---|
| `surface.base` | Mica (fallback `#F3F3F3`) | Title bar / tab strip background |
| `surface.toolbar` | `#FFFFFF` @ 70 % over Mica (fallback `#FAFAFA`) | Toolbar band, active tab (they connect) |
| `surface.tab.active` | = `surface.toolbar` | Active tab merges into toolbar |
| `surface.tab.hover` | `#000000` @ 4 % | Inactive tab hover |
| `surface.input` | `#FFFFFF` | Address bar idle |
| `surface.input.focus` | `#FFFFFF` + 2 dip `accent.default` ring | Address bar focused |
| `surface.flyout` | `#F9F9F9` (Acrylic where available) | Menus, flyouts |
| `text.primary` | `#1A1A1A` | Titles, URL host |
| `text.secondary` | `#1A1A1A` @ 62 % | URL path, inactive tab title |
| `text.disabled` | `#1A1A1A` @ 36 % | Disabled buttons |
| `icon.default` | `#1A1A1A` @ 86 % | Toolbar glyphs |
| `border.subtle` | `#000000` @ 6 % | Toolbar bottom divider, tab separators |
| `state.hover` | `#000000` @ 6 % | Button hover |
| `state.pressed` | `#000000` @ 4 % | Button pressed (+ icon at 70 %) |
| `accent.default` | Windows accent (fallback `#0F9D9A`) | Focus ring, progress bar, toggles |
| `danger` | `#C42B1C` | Close-button hover, errors |
| `sleeping` | `#6B7280` | Sleeping-tab badge |

### Dark

| Token | Value |
|---|---|
| `surface.base` | Mica (fallback `#202020`) |
| `surface.toolbar` | `#FFFFFF` @ 6 % over Mica (fallback `#2B2B2B`) |
| `surface.tab.hover` | `#FFFFFF` @ 4 % |
| `surface.input` | `#FFFFFF` @ 8 % |
| `surface.flyout` | `#2C2C2C` |
| `text.primary` | `#FFFFFF` |
| `text.secondary` | `#FFFFFF` @ 66 % |
| `text.disabled` | `#FFFFFF` @ 36 % |
| `icon.default` | `#FFFFFF` @ 90 % |
| `border.subtle` | `#FFFFFF` @ 8 % |
| `state.hover` | `#FFFFFF` @ 6 % |
| `state.pressed` | `#FFFFFF` @ 4 % |
| `accent.default` | Windows accent, light variant (fallback `#2CC5C0`) |
| `danger` | `#C42B1C` |
| `sleeping` | `#9CA3AF` |

Inactive window: `text.*` and `icon.*` drop to 45 % of their value; Mica dims itself.

## 3. Typography

| Token | Font | Size / line | Weight |
|---|---|---|---|
| `type.caption` | Segoe UI Variable Text | 11 / 14 | Regular |
| `type.tab` | Segoe UI Variable Text | 12 / 16 | Regular (active: Semibold) |
| `type.body` | Segoe UI Variable Text | 13 / 18 | Regular |
| `type.address` | Segoe UI Variable Text | 14 / 20 | Regular (host in `text.primary`, rest `text.secondary`) |
| `type.title` | Segoe UI Variable Display | 20 / 28 | Semibold |
| `type.icon` | Segoe Fluent Icons (fallback Segoe MDL2 Assets) | 10 caption, 16 toolbar | — |

Fallback for Windows 10: Segoe UI.

## 4. Spacing, size, radius

| Token | Value |
|---|---|
| `space.1 … space.8` | 4, 8, 12, 16, 20, 24, 32, 40 |
| `size.titlebar` | 40 (tab strip lives here) |
| `size.toolbar` | 44 |
| `size.progress` | 2 (overlays toolbar bottom edge) |
| `size.caption.button` | 46 × 40 |
| `size.toolbar.button` | 32 × 32, glyph 16 |
| `size.tab.height` | 34 (top at 6) |
| `size.tab.width` | min 72 · ideal 240 · pinned 40 |
| `size.address.height` | 32 |
| `radius.sm` | 4 (buttons) |
| `radius.md` | 8 (tabs top corners, address bar) |
| `radius.lg` | 12 (flyouts, menus) |

Total chrome height: **84 dip** (title/tabs 40 + toolbar 44).

## 5. Motion

| Token | Value | Use |
|---|---|---|
| `motion.fast` | 83 ms, ease-out | Hover/press color |
| `motion.normal` | 167 ms, cubic-bezier(0, 0, 0, 1) | Tab open/close, flyout open |
| `motion.slow` | 250 ms, cubic-bezier(0, 0, 0, 1) | Tab reorder settle |
| `motion.progress` | indeterminate sweep 1.2 s | Loading bar before first progress |

Respect *Settings → Accessibility → Animation effects*: when off, all durations become 0.

## 6. Elevation

| Token | Value |
|---|---|
| `elevation.flyout` | Shadow 0 8 16 @ 14 % (light) / 26 % (dark) + 1 dip `border.subtle` |
| `elevation.tooltip` | Shadow 0 4 8 @ 14 % |

## 7. Iconography

- 16 dip glyphs on a 16 grid, 1.5 dip stroke, round caps/joins, outline style; filled variant for "on" states (e.g. bookmarked star).
- Source of truth: SVG in `assets/icons/`, converted to Direct2D path geometry at build time.
- Initial set: back, forward, reload, stop, home, star, star-filled, download, menu (⋯), lock, warning, info, close-tab, new-tab, moon (sleeping), speaker, speaker-muted, pin.

## 8. Tab states (visual spec)

| State | Background | Title | Extra |
|---|---|---|---|
| Active | `surface.tab.active`, connects to toolbar | `text.primary`, Semibold | Close button always visible |
| Inactive | transparent | `text.secondary` | Separator `border.subtle` between inactive tabs |
| Hover | `surface.tab.hover` | `text.primary` | Close button appears |
| Loading | as state | as state | Favicon replaced by 16 dip spinner (`accent.default`) |
| Sleeping | as state | `text.secondary` @ 80 % | Favicon desaturated, `moon` badge 8 dip in `sleeping` |
| Discarded | as Sleeping | as Sleeping | Same visual as Sleeping (user doesn't need the difference) |
| Pinned | 40 dip wide, favicon only | — | — |
| Audible | as state | as state | `speaker` glyph before close button |
| Crashed | as state | as state | `warning` glyph replaces favicon |
