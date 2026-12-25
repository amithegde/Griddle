---
name: ux-design
description: Keeps Griddle's web pages consistent in layout, components, color, charts and behavior. Use before adding, changing or reviewing anything visible in web/.
---

# UX design

[ui.md](../../../docs/ui.md) says what each page does. This says how to build one.

## Build

1. Start from `ui/Page.tsx`: title, the controls that scope the page in
   `toolbar`, then `Card`s. Add the page to `pages.ts` and an icon of that name
   to `ui/Icon.tsx`. Pages scroll; never cap a page at the window's height.
2. Search `web/src/ui/` and `web/src/charts/` before writing markup. Extend a
   component by a prop. Move a pattern there on its second use. `ui/` and
   `charts/` primitives never import `Desk`; `components/` read it and pass
   values down.
3. Put what the user acts on in the first screen and detail below it. Keep an
   order or a selection in view with `@4xl:sticky`. Size against the page with
   container queries (`@4xl:`) and `cqh`, not the viewport: the navigation
   changes the width.
4. Give a list its own scrollbar only when its header or neighbours must stay
   put. Move such a list with `scrollTop`; `scrollIntoView` also moves the page.
   A wheel handler lets the page scroll once its element cannot.

| Need | Use |
| --- | --- |
| Action | `Button`: one `primary` a view, `secondary`, `soft` inside a panel, `alert` to fix what is broken; `IconButton` with a `label` |
| One of a few | `Segmented`; `Select` for many |
| State in words | `Badge`; `Callout` for a message in the page; `Toast` with a tone for a result or refused action |
| Numbers | `Figures` for headlines, `Facts` for name and value pairs |
| Dialog, menu | `Modal`, `Menu` with `MenuItem` |
| Nothing to show | `Empty`, saying why or what to do next |

## Style

- Use Tailwind classes with the tokens of `styles.css`. Tailwind's own palette,
  sizes, radii and shadows are off, so an unknown class does nothing. Write
  class names whole: a name built from parts is not generated.
- Components take a `tone`, not a color. Colors live only in `themes.css`. A new
  theme sets every token and is listed in `theme.ts`; a new token goes in every
  theme and in `styles.css`. `themes.test.ts` checks contrast.
- `style` is only for positions and sizes computed at run time.
- `pos` and `neg` mean gain and loss, buy and sell, working and failed. `call`
  and `put` mean the contract. Always pair a color with a sign, word or shape.
- Write labels in sentence case, 13px text, weights 400, 500 and 600. Animate
  state only, under `motion-safe:`.
- Screen space is for data. Cards are square and `gap-gutter` (4px) apart;
  controls are rounded and 8px apart.

## Charts

- Draw with `Frame`, which sizes the plot and handles pointer and arrow keys.
  D3 supplies scales, ticks, shapes and lookups; React renders the SVG. Do not
  use `d3-selection` or let D3 touch the DOM.
- Reuse `LineChart` or `MirrorBars` before writing a chart. Add series colors to
  `charts/series.ts`.
- One y axis. Name two or more series in a `Legend`, or in `Frame`'s `legend`
  when one color varies by line style (`LINES`: solid, dashed, dotted). Give
  every chart a readout on hover, and show its values somewhere as text too.
- Break a line at an unknown value. Never plot it as zero or join across it.

## Behavior

- Show unknown as `–`, keep the last values dimmed while new ones load, and say
  when shown data may be old.
- Everything works from the keyboard. `Esc` or a press outside closes the
  topmost thing. Ignore single-key shortcuts while typing and off their page.
- Ask before discarding work or changing an order. Keep `Submit order` away from
  where `Review order` was, unfocused and without a shortcut.

## Check

- [ ] Tests find elements by role, name or a `data-` attribute, never a class.
- [ ] Look at the built page in a light and a dark theme, at 1440x900 and
  1180x720, with the navigation open and collapsed, and with empty, loading,
  failed and disconnected data. Nothing is clipped or scrolls sideways.
- [ ] `ui.md` matches what the page now does.
