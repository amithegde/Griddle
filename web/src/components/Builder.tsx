import type { Desk } from "../desk";
import { Card } from "../ui/Card";
import { Chain } from "./Chain";
import { ChainCharts } from "./ChainCharts";
import { Expirations } from "./Expirations";
import { Payoff } from "./Payoff";
import { SidePanel } from "./SidePanel";
import { Stats } from "./Stats";
import { Strikes } from "./Strikes";

/**
 * The first screen holds everything needed to build and price a position: the
 * dates and strikes above the payoff, or the chain with its dates below. The chain's
 * charts stand beside it when there is room; otherwise their titles show below
 * it, so that the scroll is noticed.
 */
export function Builder({ desk, places }: { desk: Desk; places: Map<string, number> }) {
  return (
    <div className="grid gap-gutter @4xl:grid-cols-[minmax(0,1fr)_320px] @[94rem]:grid-cols-[minmax(0,1fr)_440px_320px]">
      <div className="flex h-[max(620px,calc(100cqh-44px))] min-w-0 flex-col gap-gutter @[94rem]:h-[max(620px,calc(100cqh-var(--spacing-gutter)))]">
        {desk.view === "chain" && <Chain desk={desk} />}
        <Card className="shrink-0 overflow-hidden">
          <Expirations desk={desk} />
          {desk.view === "builder" && <Strikes desk={desk} places={places} />}
        </Card>
        {desk.view === "builder" && <Payoff desk={desk} />}
        <Stats desk={desk} />
      </div>
      <SidePanel
        desk={desk}
        className="@4xl:sticky @4xl:top-0 @4xl:col-start-2 @4xl:row-span-2 @4xl:h-[calc(100cqh-var(--spacing-gutter))] @4xl:self-start @[94rem]:col-start-3 @[94rem]:row-span-1"
      />
      <ChainCharts desk={desk} className="@[94rem]:col-start-2 @[94rem]:row-start-1" />
    </div>
  );
}
