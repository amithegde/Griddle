import type { ReactNode } from "react";

import type { Desk } from "../desk";
import { HOME_PAGES, openSettings, PAGES, setHome, useHome, useSettingsTab } from "../pages";
import { Card, CardHeader } from "../ui/Card";
import { Segmented } from "../ui/Segmented";
import { SchwabSettings } from "./SchwabSettings";

export function Settings({ desk }: { desk: Desk }) {
  const tab = useSettingsTab();
  return <>
    <div className="self-start px-2 py-1">
      <Segmented label="Settings tabs" value={tab} onChange={openSettings} options={[
        { value: "general", name: "General" },
        { value: "schwab", name: "Schwab" },
      ]} />
    </div>
    {tab === "schwab" ? <SchwabSettings desk={desk} /> : <General />}
  </>;
}

function General() {
  const home = useHome();
  return (
    <Card label="General" className="max-w-[880px]">
      <CardHeader title="General" note="Kept in this browser" />
      <Setting
        name="Default page"
        does="Opens when Griddle starts, and when you click Griddle at the top left."
      >
        <Segmented
          label="Default page"
          options={HOME_PAGES.map((page) => ({ value: page, name: PAGES[page], icon: page }))}
          value={home}
          onChange={setHome}
        />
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
