import type { ReactNode } from "react";

import type { Desk } from "../desk";
import { HOME_PAGES, SETTINGS_TABS, homeLabel, settingsHref, setHome, useHome, useSettingsTab, type SettingsTab } from "../pages";
import { setTheme, THEMES, useTheme, type Theme } from "../theme";
import { Card, CardHeader } from "../ui/Card";
import { Icon } from "../ui/Icon";
import { Segmented } from "../ui/Segmented";
import { TabLinks } from "../ui/Tabs";
import { SchwabSettings } from "./SchwabSettings";
import { SecretsSettings } from "./SecretsSettings";
import { StrategySettings } from "./StrategySettings";

export function Settings({ desk }: { desk: Desk }) {
  const tab = useSettingsTab();
  return <>
    <Card>
      <TabLinks label="Settings tabs" value={tab} href={settingsHref}
        tabs={(Object.keys(SETTINGS_TABS) as SettingsTab[]).map((each) => ({ value: each, name: SETTINGS_TABS[each] }))} />
    </Card>
    {tab === "general" && <General />}
    {tab === "schwab" && <SchwabSettings desk={desk} />}
    {tab === "secrets" && <SecretsSettings desk={desk} />}
    {tab === "strategies" && <StrategySettings key={desk.token?.connectionId} desk={desk} />}
  </>;
}

function General() {
  const home = useHome();
  const theme = useTheme();
  return (
    <Card label="General">
      <CardHeader title="General" note="Kept in this browser" />
      <Setting
        name="Default page"
        does="Opens when Griddle starts, and when you click Griddle at the top left."
      >
        <Segmented
          label="Default page"
          options={HOME_PAGES.map((page) => ({ value: page, name: homeLabel(page), icon: page }))}
          value={home}
          onChange={setHome}
        />
      </Setting>
      <Setting name="Theme" does="Applies across Griddle in this browser.">
        <div role="group" aria-label="Theme" className="grid w-full grid-cols-2 gap-2 @3xl:w-[640px] @3xl:grid-cols-4">
          {(Object.keys(THEMES) as Theme[]).map((each) => (
            <button key={each} type="button" aria-pressed={each === theme} onClick={() => setTheme(each)}
              className="overflow-hidden rounded-md border border-line-strong text-left hover:border-accent aria-pressed:border-accent aria-pressed:inset-ring-1 aria-pressed:inset-ring-accent">
              <Preview theme={each} />
              <span className="flex h-8 items-center justify-between px-2.5 text-sm font-medium">
                {THEMES[each]}
                {each === theme && <Icon name="check" />}
              </span>
            </button>
          ))}
        </div>
      </Setting>
    </Card>
  );
}

/** A page in small, in the theme's own colors whatever the current one. */
function Preview({ theme }: { theme: Theme }) {
  return (
    <span data-theme={theme} aria-hidden="true" className="flex h-20 gap-1 bg-canvas p-1.5">
      <span className="flex w-3 flex-col items-center gap-1 bg-sidebar py-1">
        <span className="size-1.5 rounded-full bg-accent" />
        <span className="size-1.5 rounded-full bg-sidebar-muted" />
      </span>
      <span className="flex min-w-0 flex-1 flex-col justify-between border border-line bg-surface p-1.5">
        <span className="h-1 w-3/5 rounded-full bg-ink" />
        <span className="h-1 w-4/5 rounded-full bg-muted" />
        <span className="flex gap-1">
          <span className="h-2 flex-1 rounded-full bg-pos" />
          <span className="h-2 flex-1 rounded-full bg-neg" />
        </span>
        <span className="h-2.5 w-1/2 self-end rounded-full bg-primary" />
      </span>
    </span>
  );
}

function Setting({
  name,
  does,
  children,
}: {
  name: string;
  does: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 border-t border-line px-3 py-3">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="font-medium">{name}</span>
        <span className="text-sm text-muted">{does}</span>
      </div>
      {children}
    </div>
  );
}
