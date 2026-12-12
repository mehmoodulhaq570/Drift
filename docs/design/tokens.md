# Drift Design Tokens — v2 (approved 2026-11-02)

Single source of truth for the browser chrome. `src/ui/theme.rs` mirrors this file 1:1 (from MVP 0.2);
the mockups live in `design/` (canvas source) and the shared design canvas.
All sizes are in DIPs (1 dip = 1/96 inch).

## 1. Brand

| Token | Value | Notes |
|---|---|---|
| `brand.name` | Drift | Wordmark: Segoe UI Variable Display Semibold, tracking −1 % |
| `brand.logo` | **D-Wake** monogram | A "D" with speed lines trailing on the left, white on an accent rounded square |
| `brand.accent` | **Indigo `#5B5BF0`** | Logo background, accent in light theme |
| `brand.accent.dark` | `#8E8EFF` (UI) · `#7373F5` (logo tile) | Lifted indigo for dark surfaces |

### Logo construction (32 × 32 grid)

- Tile: rounded square, radius 9, fill `brand.accent`.
- "D": path `M13 8.5 H16.5 A7.5 7.5 0 0 1 16.5 23.5 H13 Z`, white stroke 2.6 (2.8 at ≤ 32 px), round joins.
- Wake: three lines `M6 12.5H9.5`, `M4.5 16H9.5`, `M6 19.5H9.5`, white at 60 % opacity, stroke 2, round caps.
- 16 px variant: thicker "D" (stroke 3.6) and a single wake line — must stay legible.
- App icon sizes: 16, 20, 24, 32, 40, 48, 64, 256 (`assets/icons/drift.ico`, drawn by `scripts/make-icon.ps1`,
  embedded in `drift.exe` by `build.rs`; colour `brand.accent`).

## 2. Color (semantic)

The accent is Drift Indigo by default; a setting may switch to the Windows accent color later.

### Light

| Token | Value | Use |
|---|---|---|
| `surface.base` | Mica (fallback `#ECEEF1`) | Window background behind tabs, toolbar and page card |
| `surface.tab.active` | `#FFFFFF` + shadow `0 1 2 @8%` + 1 dip ring `@4%` | Active tab pill |
| `surface.tab.hover` | `#000000` @ 4.5 % | Inactive tab hover |
| `surface.input` | `#FFFFFF` + 1 dip ring `#000` @ 7 % | Address bar |
| `surface.chip` | `#F0F1F3` | Site chip inside the address bar |
| `surface.page` | `#FFFFFF` + ring `@6%` + shadow `0 2 10 @5%` | Floating page card |
| `surface.tile` | `#F1F2F4` | New-tab quick links |
| `text.primary` | `#16171A` | Titles, host name |
| `text.secondary` | `#5A5E66` | URL path, inactive tab title |
| `text.disabled` | `#A7AAB0` | Disabled buttons |
| `icon.default` | `#2A2C31` | Toolbar glyphs |
| `state.hover` | `#000000` @ 6 % | Button hover |
| `state.pressed` | `#000000` @ 3.5 % | Button pressed |
| `accent.default` | `#5B5BF0` | Focus ring, loading bar, toggles |
| `accent.soft` / `accent.on-soft` | `#ECECFE` / `#3D3DC4` | Memory pill background / text |
| `sleeping` | `#7A7F88` | Moon badge on sleeping tabs |
| `danger` | `#C42B1C` | Close-button hover, errors |

### Dark

| Token | Value |
|---|---|
| `surface.base` | Mica (fallback `#1C1D20`) |
| `surface.tab.active` | `#2E3036` + shadow `0 1 2 @40%` + ring white @ 5 % |
| `surface.tab.hover` | `#FFFFFF` @ 5 % |
| `surface.input` | `#2A2C31` + ring white @ 7 % |
| `surface.chip` | `#363940` |
| `surface.page` | `#16171A` + ring white @ 6 % + shadow `0 2 12 @35%` |
| `surface.tile` | `#24262B` |
| `text.primary` | `#F3F4F6` |
| `text.secondary` | `#A6ABB3` |
| `text.disabled` | `#5E626A` |
| `icon.default` | `#E4E6EA` |
| `state.hover` | `#FFFFFF` @ 8 % |
| `state.pressed` | `#FFFFFF` @ 5 % |
| `accent.default` | `#8E8EFF` |
| `accent.soft` / `accent.on-soft` | `#8E8EFF` @ 16 % / `#B9B9FF` |
| `sleeping` | `#8D929B` |
| `danger` | `#C42B1C` (close hover) · `#FF6B5B` (inline error glyphs) |

Inactive window: `text.*` and `icon.*` drop to 45 % of their value; Mica dims itself.

## 3. Typography

| Token | Font | Size / line | Weight |
|---|---|---|---|
| `type.caption` | Segoe UI Variable Text | 11 / 14 | Regular |
| `type.tab` | Segoe UI Variable Text | 12 / 16 | Regular (active: Semibold) |
| `type.chip` | Segoe UI Variable Text | 13 / 18 | Semibold (site chip, memory pill 12) |
| `type.address` | Segoe UI Variable Text | 14 / 20 | Regular |
| `type.display` | Segoe UI Variable Display | 30 / 36 | Semibold (new-tab heading) |
| `type.icon` | Segoe Fluent Icons (fallback Segoe MDL2 Assets) | 10 caption buttons | — |

Fallback for Windows 10: Segoe UI.

## 4. Layout, size, radius

| Token | Value |
|---|---|
| `space.1 … space.8` | 4, 8, 12, 16, 20, 24, 32, 40 |
| `size.titlebar` | 44 (tab pills, centered vertically) |
| `size.toolbar` | 48 |
| `size.page.inset` | 8 (left, right, bottom margin around the page card) |
| `size.progress` | 2 (top edge of the page card) |
| `size.caption.button` | 46 × 40 |
| `size.toolbar.button` | 36 × 36, glyph 16 |
| `size.tab` | height 32 · width min 72 / ideal 220 · pinned 40 |
| `size.address` | height 36, max width 760, centered |
| `size.bookmark-bar` | row 32 under the toolbar · items 28 high, radius 10, title max 150 · star button 28 round |
| `radius.tab` | 10 |
| `radius.button` | 10 |
| `radius.address` | 18 (full pill) |
| `radius.page` | 12 |
| `radius.flyout` | 12 |

Total chrome height: **92 dip** (title/tabs 44 + toolbar 48) plus the 8 dip page inset; 124 dip with the
bookmarks bar.

## 5. Motion

| Token | Value | Use |
|---|---|---|
| `motion.fast` | 83 ms, ease-out | Hover/press color |
| `motion.normal` | 167 ms, cubic-bezier(0, 0, 0, 1) | Tab open/close, flyout open |
| `motion.slow` | 250 ms, cubic-bezier(0, 0, 0, 1) | Tab reorder settle |
| `motion.progress` | indeterminate sweep 1.2 s | Loading bar before first progress |

Respect *Settings → Accessibility → Animation effects*: when off, all durations become 0.

## 6. Iconography

- 16 dip glyphs on a 16 grid, 1.6 dip stroke, round caps/joins, outline style; filled variant for "on" states (bookmarked star).
- Source of truth: SVG in `assets/icons/`, converted to Direct2D path geometry.
- Initial set: back, forward, reload, stop, star, star-filled, download, menu (⋯), lock, warning, close-tab, new-tab, moon (sleeping), speaker, speaker-muted, pin, search.

## 7. Tab states

| State | Background | Title | Extra |
|---|---|---|---|
| Active | `surface.tab.active` pill | `text.primary`, Semibold | Close button always visible |
| Inactive | transparent | `text.secondary` | — |
| Hover | `surface.tab.hover` | `text.primary` | Close button appears |
| Loading | as state | as state | Favicon replaced by 16 dip spinner in `accent.default` |
| Sleeping / Discarded | as state | `text.secondary` | Favicon at 45 % opacity, `moon` glyph in `sleeping` at the right |
| Pinned | 40 dip pill, favicon only | — | — |
| Audible | as state | as state | `speaker` glyph before the close button |
| Crashed | as state | as state | `warning` glyph in `danger` replaces the favicon |

## 8. Signature elements

- **Floating page card:** the web content sits in a rounded (12) card inset 8 dip from the window edges, over Mica.
- **Site chip:** the address bar shows the host in its own chip; the path is secondary text.
- **Memory pill:** "N sleeping" pill in `accent.soft` in the toolbar; opens the performance flyout (MVP 0.4).
