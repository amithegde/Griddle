import type { ReactNode } from "react";

import type { Desk } from "../desk";
import { HOME_PAGES, SETTINGS_TABS, homeLabel, settingsHref, setHome, useHome, useSettingsTab, type SettingsTab } from "../pages";
import { setTheme, THEMES, useTheme, type Theme } from "../theme";
import { Card, CardHeader } from "../ui/Card";
import { Segmented } from "../ui/Segmented";
import { Select } from "../ui/Field";
import { SchwabSettings } from "./SchwabSettings";
import { StrategySettings } from "./TradePages";

export function Settings({ desk }: { desk: Desk }) {
  const tab = useSettingsTab();
  return <>
    <nav aria-label="Settings tabs" className="flex flex-wrap gap-1 self-start px-2 py-1">
      {(Object.keys(SETTINGS_TABS) as SettingsTab[]).map((each) => <a key={each} href={settingsHref(each)}
        aria-current={tab === each ? "page" : undefined}
        className="inline-flex h-7 items-center rounded-full px-3 text-sm font-medium text-secondary hover:bg-hover hover:text-ink aria-[current=page]:bg-selected aria-[current=page]:text-ink">
        {SETTINGS_TABS[each]}
      </a>)}
    </nav>
    {tab === "schwab" ? <SchwabSettings desk={desk} /> : tab === "strategies"
      ? <StrategySettings key={desk.token?.connectionId} desk={desk} /> : <General />}
  </>;
}

function General() {
  const home = useHome();
  const theme = useTheme();
  return (
    <Card label="General" className="max-w-[880px]">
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
        <Select className="w-40" aria-label="Theme" value={theme}
          onChange={(event) => setTheme(event.target.value as Theme)}>
          {Object.entries(THEMES).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </Select>
      </Setting>
    </Card>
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
