import { useCallback, useEffect, useState } from "react";

import { tokenSummary } from "../connection";
import type { Desk } from "../desk";
import { pageHref, PAGES, useHome, type Page } from "../pages";
import { setTheme, THEMES, useTheme, type Theme } from "../theme";
import { Beacon } from "../ui/Badge";
import { Icon } from "../ui/Icon";
import { Menu, MenuItem, MenuTitle, type Anchor } from "../ui/Menu";
import { cx } from "../ui/tone";

const KEY = "griddle.nav";
/** Below this the navigation starts as icons, unless the user has chosen. */
const ROOMY_PX = 1280;

const item =
  "flex h-9 w-full items-center gap-2.5 rounded-md px-2.5 text-left font-medium text-sidebar-muted transition-colors hover:bg-sidebar-active hover:text-sidebar-ink aria-[current=page]:bg-sidebar-active aria-[current=page]:text-sidebar-ink";

/** Pages at the top; the theme and the Schwab connection at the bottom. */
export function Sidebar({
  desk,
  page,
  openAccount,
}: {
  desk: Desk;
  page: Page;
  openAccount: () => void;
}) {
  const [wide, setWide] = useState(() => {
    const stored = window.localStorage.getItem(KEY);
    return stored ? stored === "wide" : window.innerWidth >= ROOMY_PX;
  });
  const toggle = useCallback(() => {
    window.localStorage.setItem(KEY, wide ? "narrow" : "wide");
    setWide(!wide);
  }, [wide]);
  useEffect(() => {
    const keydown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return;
      if (event.key.toLowerCase() !== "b") return;
      event.preventDefault();
      toggle();
    };
    window.addEventListener("keydown", keydown);
    return () => window.removeEventListener("keydown", keydown);
  }, [toggle]);
  const home = useHome();
  const flip = `${wide ? "Collapse" : "Expand"} navigation`;
  return (
    <nav
      aria-label="Main"
      data-wide={wide}
      className={cx(
        "flex shrink-0 flex-col gap-1 overflow-x-hidden overflow-y-auto border-r border-sidebar-line bg-sidebar p-2.5 text-sidebar-ink transition-[width] duration-200 *:shrink-0 motion-reduce:transition-none [&_:focus-visible]:-outline-offset-2 [&_:focus-visible]:outline-sidebar-ink",
        wide ? "w-54" : "w-14",
      )}
    >
      <div className={cx("mb-2 flex items-center", wide ? "h-9 justify-between" : "flex-col gap-1")}>
        <a
          href={pageHref(home)}
          aria-label="Griddle home"
          title={`Go to ${PAGES[home]}`}
          className={cx(
            "flex h-9 items-center gap-2 rounded-md text-xl font-semibold hover:bg-sidebar-active",
            wide ? "px-2" : "w-9 justify-center",
          )}
        >
          <span className="flex size-5 items-center justify-center rounded-md bg-sidebar-ink text-sidebar">
            <Icon name="logo" size={16} />
          </span>
          {wide && "Griddle"}
        </a>
        <button
          aria-label={flip}
          aria-expanded={wide}
          title={`${flip} (Ctrl+B)`}
          onClick={toggle}
          className="flex size-9 items-center justify-center rounded-md text-sidebar-muted hover:bg-sidebar-active hover:text-sidebar-ink"
        >
          <Icon name="sidebar" size={16} />
        </button>
      </div>
      {(Object.keys(PAGES) as Page[]).map((each) => (
        <a
          key={each}
          href={pageHref(each)}
          aria-current={each === page ? "page" : undefined}
          aria-label={PAGES[each]}
          title={wide ? undefined : PAGES[each]}
          className={item}
        >
          <Icon name={each} size={16} />
          {wide && PAGES[each]}
        </a>
      ))}
      <div className="flex-1" />
      <ThemeSwitch wide={wide} />
      <Connection desk={desk} wide={wide} open={openAccount} />
    </nav>
  );
}

/** Each theme's own navigation color and accent, whatever the current one. */
function Swatch({ theme }: { theme: Theme }) {
  return (
    <span
      data-theme={theme}
      aria-hidden="true"
      className="flex size-5 items-center justify-center rounded-full border border-line-strong bg-sidebar"
    >
      <span className="size-2 rounded-full bg-accent" />
    </span>
  );
}

function ThemeSwitch({ wide }: { wide: boolean }) {
  const current = useTheme();
  const [anchor, setAnchor] = useState<Anchor | null>(null);
  const themes = Object.keys(THEMES) as Theme[];
  if (wide) {
    return (
      <div
        role="group"
        aria-label="Theme"
        className="flex flex-col gap-1.5 border-t border-sidebar-line px-2.5 pt-2.5 pb-1 text-sm"
      >
        <span className="flex justify-between">
          <span className="text-sidebar-muted">Theme</span>
          {THEMES[current]}
        </span>
        <span className="-mx-0.5 flex justify-between">
          {themes.map((theme) => (
            <button
              key={theme}
              aria-label={THEMES[theme]}
              aria-pressed={theme === current}
              title={THEMES[theme]}
              onClick={() => setTheme(theme)}
              className="rounded-full p-0.5 aria-pressed:outline-2 aria-pressed:outline-sidebar-ink"
            >
              <Swatch theme={theme} />
            </button>
          ))}
        </span>
      </div>
    );
  }
  return (
    <>
      <button
        aria-label="Theme"
        aria-haspopup="menu"
        title={`Theme: ${THEMES[current]}`}
        onClick={(event) => setAnchor(event.currentTarget.getBoundingClientRect())}
        className={item}
      >
        <Icon name="palette" size={16} />
      </button>
      {anchor && (
        <Menu anchor={anchor} label="Theme" onClose={() => setAnchor(null)}>
          <MenuTitle>Theme</MenuTitle>
          {themes.map((theme) => (
            <MenuItem
              key={theme}
              end={theme === current && <Icon name="check" />}
              onClick={() => {
                setAnchor(null);
                setTheme(theme);
              }}
            >
              <span className="flex items-center gap-2">
                <Swatch theme={theme} />
                {THEMES[theme]}
              </span>
            </MenuItem>
          ))}
        </Menu>
      )}
    </>
  );
}

/** Schwab's state at a glance: a light, and in words how long it lasts. */
function Connection({ desk, wide, open }: { desk: Desk; wide: boolean; open: () => void }) {
  const [summary, tone] = tokenSummary(desk.tokenUnknown ? null : desk.token, desk.now());
  return (
    <button
      aria-label={`Schwab connection: ${summary}`}
      aria-haspopup="dialog"
      title={wide ? undefined : `Schwab: ${summary}`}
      onClick={open}
      className={cx(
        "flex items-center gap-2.5 rounded-md border border-sidebar-line text-left transition-colors hover:bg-sidebar-active",
        wide ? "min-h-12 px-2.5 py-1.5" : "h-9 justify-center",
      )}
    >
      <span className="flex w-4 justify-center">
        <Beacon tone={tone} />
      </span>
      {wide && (
        <span className="flex min-w-0 flex-col">
          <span className="font-medium">Schwab</span>
          <span className="text-xs text-sidebar-muted">{summary}</span>
        </span>
      )}
    </button>
  );
}
