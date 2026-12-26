import { useState, type FormEvent, type ReactNode } from "react";

import {
  routes,
  type CreateTrackedPositionRequest,
  type OrderRole,
  type PositionOrder,
  type SavePositionStrategyRequest,
  type TrackedPosition,
  type TradeMode,
} from "../api.gen";
import type { Desk } from "../desk";
import { MAX_ORDERS } from "../entry";
import {
  bound,
  easternTime,
  gain,
  grouped,
  known,
  money,
  optionLabel,
  optionParts,
  symbolName,
  time,
  title,
  UNKNOWN,
} from "../format";
import {
  canAssign,
  closingPicks,
  modeTone,
  shapeName,
  stateTones,
  terminalPosition,
  workingOrder,
} from "../orders";
import { builderHref, pageHref, positionHref, usePositionFocus } from "../pages";
import { Badge } from "../ui/Badge";
import { Button, ButtonLink, IconButton } from "../ui/Button";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Copy } from "../ui/Copy";
import { Field, Input, Select } from "../ui/Field";
import { Facts, Metric } from "../ui/Figures";
import { Segmented, type Option } from "../ui/Segmented";
import { Tabs } from "../ui/Tabs";
import { cx } from "../ui/tone";
import { AssignForm, CancelAction, LedgerMessages, StrategyOptions } from "./LedgerParts";
import { OrderRow } from "./OrderRow";
import { PositionPayoff } from "./PositionPayoff";
import { PriceHistory } from "./PriceHistory";
import { useLedger, type Ledger } from "./useLedger";

const DAY_MS = 86_400_000;
const DRAGGED = "text/griddle-order";

type Period = "all" | "today" | "week" | "month" | "quarter" | "ytd" | "year" | "custom";
type Expiry = "all" | "same" | "later";
type Sort = "newest" | "expiration" | "profit";

const PERIODS: Option<Period>[] = [
  { value: "all", name: "All" },
  { value: "today", name: "Today" },
  { value: "week", name: "1W" },
  { value: "month", name: "1M" },
  { value: "quarter", name: "3M" },
  { value: "ytd", name: "YTD" },
  { value: "year", name: "1Y" },
  { value: "custom", name: "Custom" },
];

/** The first ET date of a period, or null for one without a start. */
function periodStart(period: Period, now: number, from: string): string | null {
  const today = easternTime(now).date;
  const ago = (days: number) => easternTime(now - days * DAY_MS).date;
  switch (period) {
    case "all": return null;
    case "today": return today;
    case "week": return ago(7);
    case "month": return ago(30);
    case "quarter": return ago(91);
    case "ytd": return `${today.slice(0, 4)}-01-01`;
    case "year": return ago(365);
    case "custom": return from || null;
  }
}

/** When the position opened, or was created while nothing has filled. */
const startOf = (position: TrackedPosition): number =>
  position.summary.openedAt ?? position.createdAt;
/** The date a period filters by: the close of a finished position, else its start. */
const dateOf = (position: TrackedPosition): string =>
  easternTime(position.summary.closedAt ?? startOf(position)).date;

/** The nearest expiration a position was, or is to be, opened with. */
function expirationOf(position: TrackedPosition): string | null {
  const opening = position.orders.filter(({ role }) => role === "opening");
  const filled = opening.filter(({ filledUnits }) => filledUnits !== 0);
  return (filled.length > 0 ? filled : opening)
    .flatMap(({ order }) => order.ticket.legs.flatMap((leg) => optionParts(leg.symbol)?.date ?? []))
    .sort()[0] ?? null;
}

const openedOnExpiration = (position: TrackedPosition): boolean =>
  expirationOf(position) === easternTime(startOf(position)).date;

const SORTS: Record<Sort, (a: TrackedPosition, b: TrackedPosition) => number> = {
  newest: (a, b) => startOf(b) - startOf(a),
  expiration: (a, b) =>
    (a.summary.daysToExpiration ?? Infinity) - (b.summary.daysToExpiration ?? Infinity) || 0,
  profit: (a, b) =>
    (b.summary.profitLossCents ?? -Infinity) - (a.summary.profitLossCents ?? -Infinity) || 0,
};

export function Positions({ desk, addOrder }: { desk: Desk; addOrder: (position: TrackedPosition) => void }) {
  const ledger = useLedger(desk);
  const { book } = ledger;
  const focusedId = usePositionFocus();
  const [tab, setTab] = useState<"active" | "closed">("active");
  const [search, setSearch] = useState("");
  const [period, setPeriod] = useState<Period>("all");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [expiry, setExpiry] = useState<Expiry>("all");
  const [mode, setMode] = useState<"all" | TradeMode>("all");
  const [sort, setSort] = useState<Sort>("newest");
  const [creating, setCreating] = useState(false);
  const [open, setOpen] = useState<ReadonlySet<string>>(() => new Set());

  const start = periodStart(period, desk.now(), from);
  const end = period === "custom" && to ? to : null;
  const text = search.trim().toUpperCase();
  const matches = book?.positions.filter((position) =>
    (mode === "all" || position.mode === mode) &&
    (expiry === "all" || openedOnExpiration(position) === (expiry === "same")) &&
    (start === null || dateOf(position) >= start) &&
    (end === null || dateOf(position) <= end) &&
    `${position.name} ${symbolName(position.symbol)}`.toUpperCase().includes(text)) ?? [];
  const active = matches.filter((position) => !terminalPosition(position));
  const closed = matches.filter(terminalPosition);
  const shown = focusedId
    ? book?.positions.filter((position) => position.positionId === focusedId) ?? []
    : [...(tab === "active" ? active : closed)].sort(SORTS[sort]);
  const unassigned = book?.orders.filter(canAssign) ?? [];
  const toggle = (id: string) => setOpen((old) => {
    const next = new Set(old);
    if (!next.delete(id)) next.add(id);
    return next;
  });
  const allOpen = shown.length > 0 && shown.every((position) => open.has(position.positionId));
  const filtered = text !== "" || period !== "all" || expiry !== "all" || mode !== "all";

  return <>
    <LedgerMessages ledger={ledger} />
    <Card aria-busy={ledger.updating}>
      <div className="flex flex-wrap items-center gap-2 pr-2">
        {focusedId
          ? <ButtonLink variant="soft" icon="left" className="my-1 ml-2" href={pageHref("positions")}>All positions</ButtonLink>
          : <Tabs label="Show positions" value={tab} onChange={setTab} tabs={[
            { value: "active", name: "Active", note: book ? active.length : undefined },
            { value: "closed", name: "Closed", note: book ? closed.length : undefined },
          ]} />}
        <div className="ml-auto flex flex-wrap items-center justify-end gap-2 py-0.5 pl-2">
        {!focusedId && <>
          <Input className="max-w-48" type="search" placeholder="Name or symbol" aria-label="Search positions"
            value={search} onChange={(event) => setSearch(event.target.value)} />
          <Button variant="soft" disabled={shown.length === 0}
            onClick={() => setOpen(new Set(allOpen ? [] : shown.map((position) => position.positionId)))}>
            {allOpen ? "Collapse all" : "Expand all"}
          </Button>
        </>}
        <Button aria-expanded={creating} onClick={() => setCreating(!creating)}>Create position</Button>
        <ButtonLink variant="primary" icon="plus" href={pageHref("builder")}>New trade</ButtonLink>
        </div>
      </div>
      {creating && <CreateForm desk={desk} ledger={ledger} close={() => setCreating(false)}
        created={(position) => {
          setTab("active");
          setOpen((old) => new Set(old).add(position.positionId));
          if (focusedId) window.location.hash = positionHref(position.positionId);
        }} />}
      {!focusedId && <div className="flex flex-wrap items-center gap-x-5 gap-y-1.5 border-t border-line px-3 py-1.5">
        <Filter name={tab === "active" ? "Opened" : "Closed"}>
          <Segmented label="Period" value={period} onChange={setPeriod} options={PERIODS} />
        </Filter>
        {period === "custom" && <span className="flex items-center gap-1.5">
          <Input type="date" aria-label="From (ET)" className="max-w-36" max={to || undefined} value={from} onChange={(event) => setFrom(event.target.value)} />
          <span className="text-muted">to</span>
          <Input type="date" aria-label="Through (ET)" className="max-w-36" min={from || undefined} value={to} onChange={(event) => setTo(event.target.value)} />
        </span>}
        <Filter name="Expiration">
          <Segmented label="Expiration" value={expiry} onChange={setExpiry} options={[
            { value: "all", name: "All" },
            { value: "same", name: "0DTE", title: "Opened on the day of its nearest expiration" },
            { value: "later", name: "Multi-day" },
          ]} />
        </Filter>
        <Filter name="Trade">
          <Segmented label="Trade mode" value={mode} onChange={setMode} options={[
            { value: "all", name: "All" }, { value: "live", name: "Live" }, { value: "paper", name: "Paper" },
          ]} />
        </Filter>
        <Select aria-label="Sort positions" className="ml-auto max-w-40" value={sort} onChange={(event) => setSort(event.target.value as Sort)}>
          <option value="newest">Newest first</option>
          <option value="expiration">Nearest expiration</option>
          <option value="profit">Highest profit</option>
        </Select>
      </div>}
    </Card>
    {shown.map((position) => <PositionRow key={position.positionId} desk={desk} ledger={ledger} position={position}
      addOrder={() => addOrder(position)}
      open={focusedId !== null || open.has(position.positionId)}
      toggle={focusedId ? undefined : () => toggle(position.positionId)} />)}
    {book && shown.length === 0 && <Card>
      <Empty className="flex-col gap-3 py-16!">
        {focusedId ? "This position could not be found."
          : filtered ? "No positions match these filters."
          : tab === "closed" ? "Positions appear here once every contract is closed or has expired."
          : "A position groups an opening order with its adjustments and its close. A paper order creates one."}
        {!focusedId && !filtered && tab === "active" && <ButtonLink href={pageHref("builder")}>Build a trade</ButtonLink>}
      </Empty>
    </Card>}
    {unassigned.length > 0 && <Unassigned desk={desk} ledger={ledger} />}
    {book === null && !ledger.loadError && <Card><Empty>Loading positions…</Empty></Card>}
  </>;
}

function Filter({ name, children }: { name: string; children: ReactNode }) {
  return <span className="flex items-center gap-2">
    <span className="text-sm text-muted">{name}</span>
    {children}
  </span>;
}

function CreateForm({ desk, ledger, close, created }: {
  desk: Desk; ledger: Ledger; close: () => void; created: (position: TrackedPosition) => void;
}) {
  const [request, setRequest] = useState<CreateTrackedPositionRequest>({
    name: "", symbol: "", mode: "paper", strategyId: null,
  });
  const change = (part: Partial<CreateTrackedPositionRequest>) => setRequest({ ...request, ...part });
  return <form aria-label="Create position" className="flex flex-wrap items-end gap-2 border-t border-line p-3" onSubmit={(event: FormEvent) => {
    event.preventDefault();
    void ledger.perform(async () => {
      created(await desk.api.post<TrackedPosition>(routes.TRACKED_POSITIONS, request));
      close();
      ledger.setNotice("Position created.");
    });
  }}>
    <Field label="Position name" className="w-56"><Input required maxLength={120} autoFocus value={request.name}
      onChange={(event) => change({ name: event.target.value })} /></Field>
    <Field label="Underlying" className="w-28"><Input required value={request.symbol} className="uppercase"
      onChange={(event) => change({ symbol: event.target.value })} /></Field>
    <Field label="Trade mode" className="w-28"><Select value={request.mode}
      onChange={(event) => change({ mode: event.target.value as TradeMode })}>
      <option value="paper">Paper</option><option value="live">Live</option>
    </Select></Field>
    <Field label="Strategy" className="w-48"><Select value={request.strategyId ?? ""}
      onChange={(event) => change({ strategyId: event.target.value || null })}>
      <StrategyOptions strategies={ledger.book?.strategies ?? []} />
    </Select></Field>
    <Button type="submit" disabled={ledger.busy || !request.name.trim() || !request.symbol.trim()}>Save position</Button>
    <Button type="button" variant="soft" onClick={close}>Back</Button>
  </form>;
}

/** Orders that belong to no position, to drop on one or assign from here. */
function Unassigned({ desk, ledger }: { desk: Desk; ledger: Ledger }) {
  const [open, setOpen] = useState(false);
  const [assigning, setAssigning] = useState<string | null>(null);
  const { book, busy } = ledger;
  const orders = book?.orders.filter(canAssign) ?? [];
  return <Card label="Unassigned orders">
    <CardHeader title="Unassigned orders" note={orders.length}>
      <span className="text-sm text-muted">Drag one onto a position, or assign it.</span>
      <Button variant="soft" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? "Hide" : "Show"}</Button>
    </CardHeader>
    {open && orders.map((order) => <div key={order.orderId} draggable={!busy}
      onDragStart={(event) => {
        event.dataTransfer.setData(DRAGGED, order.orderId);
        event.dataTransfer.effectAllowed = "move";
      }}>
      <OrderRow order={order} role={order.orderRole} now={desk.now()} actions={<>
        <CancelAction desk={desk} order={order} cancel={ledger.cancel} />
        <Button aria-expanded={assigning === order.orderId}
          onClick={() => setAssigning(assigning === order.orderId ? null : order.orderId)}>Assign…</Button>
      </>} />
      {assigning === order.orderId && <AssignForm order={order} positions={book?.positions ?? []} busy={busy}
        assign={(positionId, role) => void ledger.assign(order.orderId, positionId, role)
          .then((done) => { if (done) setAssigning(null); })} />}
    </div>)}
  </Card>;
}

type Panel = "orders" | "payoff" | "prices" | "settings";

function PositionRow({ desk, ledger, position, open, toggle, addOrder }: {
  desk: Desk;
  ledger: Ledger;
  position: TrackedPosition;
  open: boolean;
  /** Missing when the page is about this position alone. */
  toggle?: () => void;
  addOrder: () => void;
}) {
  const [drop, setDrop] = useState(false);
  const [panel, setPanel] = useState<Panel>("orders");
  const { summary, contracts } = position;
  const working = position.orders.filter(({ order }) => workingOrder(order));
  const strategy = ledger.book?.strategies.find((each) => each.strategyId === position.strategyId);
  const readOnly = terminalPosition(position);
  const canDrop = (types: readonly string[]) => !readOnly && !ledger.busy && types.includes(DRAGGED);
  const held = contracts?.filter((contract) => contract.closingLeg && contract.contract) ?? [];
  const closing = closingPicks(position);
  const close = () => {
    const apply = () => {
      if (desk.startPositionOrders(position, closing)) {
        window.location.hash = builderHref(position.positionId);
      }
    };
    if (desk.hasDraft(position.positionId)) desk.ask({ kind: "replaceTicket", apply });
    else apply();
  };
  const shape = shapeName(summary.strategyType);
  const count = position.orders.length;
  const facts = [
    shape && `${shape}${summary.units && summary.units > 1 ? ` ×${summary.units}` : ""}`,
    strategy && strategy.name !== position.name && strategy.name,
    `${count} ${count === 1 ? "order" : "orders"}`,
    summary.openedAt === null ? `Created ${time(position.createdAt)}` : `Opened ${time(summary.openedAt)}`,
    summary.closedAt !== null && `Closed ${time(summary.closedAt)}`,
  ].filter(Boolean);
  return <Card label={position.name} className={cx(open && "border-line-strong", drop && "inset-ring-2 inset-ring-accent")}
    onDragOver={(event) => {
      if (canDrop(event.dataTransfer.types)) { event.preventDefault(); setDrop(true); }
    }}
    onDragLeave={(event) => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDrop(false);
    }}
    onDrop={(event) => {
      event.preventDefault();
      setDrop(false);
      const id = event.dataTransfer.getData(DRAGGED);
      if (id && canDrop(event.dataTransfer.types)) void ledger.assign(id, position.positionId, null);
    }}>
    <div className={cx("grid items-center gap-x-6 gap-y-2 py-2.5 pr-3 pl-2 @3xl:grid-cols-[minmax(0,1fr)_auto] @5xl:grid-cols-[minmax(0,1fr)_auto_auto]", open && "bg-raised")}>
      <div className="flex min-w-0 items-center gap-2">
        {toggle && <IconButton icon="right" label={`${open ? "Collapse" : "Expand"} ${position.name}`} aria-expanded={open}
          className="transition-transform motion-reduce:transition-none aria-expanded:rotate-90" onClick={toggle} />}
        <div className="min-w-0 pl-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <span className="text-lg font-semibold">{symbolName(position.symbol)}</span>
            <h2 className="min-w-0 wrap-anywhere text-lg font-medium">{position.name}</h2>
            <Badge tone={stateTones[position.state]}>{title(position.state)}</Badge>
            <Badge tone={modeTone(position.mode)}>{title(position.mode)}</Badge>
            {working.length > 0 && <Badge tone="warn">{working.length} working</Badge>}
            {!readOnly && desk.hasDraft(position.positionId) && <Badge tone="accent" title="Legs in the builder that were not sent">Draft order</Badge>}
          </div>
          <p className="mt-0.5 text-sm text-muted">{facts.join(" · ")}</p>
        </div>
      </div>
      <Metrics position={position} />
      {!readOnly && <div className="flex flex-wrap justify-end gap-1.5 @3xl:col-span-2 @5xl:col-span-1">
        {held.length > 0 && <Button disabled={!desk.canStartPositionOrder || closing.length > MAX_ORDERS}
          title={closing.length > MAX_ORDERS ? `This takes more than ${MAX_ORDERS} orders. Close one order at a time.`
            : closing.length > 1 ? `Builds ${closing.length} closing orders to review together` : "Builds a closing order to review"}
          onClick={close}>Close all</Button>}
        <ButtonLink variant="soft" icon="builder" href={builderHref(position.positionId)}
          title="Open the position in the Builder">Build order</ButtonLink>
        <Button icon="plus" aria-label="Add order" disabled={!desk.canStartPositionOrder} onClick={addOrder}>Order</Button>
      </div>}
    </div>
    {open && <div className="border-t border-line-strong bg-canvas p-2 @3xl:px-3">
      <div className="min-w-0 border border-line bg-surface">
      <div className="flex flex-wrap items-center gap-x-4 pr-3 pl-6">
        <Tabs label={`${position.name} details`} value={panel} onChange={setPanel} tabs={[
          { value: "orders", name: "Orders", note: count },
          { value: "payoff", name: "Payoff" },
          { value: "prices", name: "Prices" },
          { value: "settings", name: "Settings" },
        ]} />
        <span className="ml-auto min-w-0 text-xs text-muted"><Copy name="position ID" value={position.positionId} /></span>
      </div>
      {panel === "orders" ? <Contents desk={desk} ledger={ledger} position={position} />
        : panel === "payoff" ? <div className="flex min-h-40 flex-col border-t border-line"><PositionPayoff desk={desk} position={position} /></div>
        : panel === "prices" ? <div className="flex min-h-40 flex-col border-t border-line"><PriceHistory desk={desk} positionId={position.positionId} /></div>
        : <Settings desk={desk} ledger={ledger} position={position} />}
      </div>
    </div>}
  </Card>;
}

/** The figures a trader scans a list of positions for. */
function Metrics({ position }: { position: TrackedPosition }) {
  const { summary } = position;
  const entry = summary.entryDebitCents;
  const profit = summary.profitLossCents;
  const closed = summary.closedAt !== null;
  const exit = summary.exitCreditCents;
  const days = summary.daysInTrade;
  const old = summary.markFeed !== null && summary.markFeed !== "live";
  return <dl className="flex flex-wrap gap-x-3 gap-y-2 pl-10 @3xl:gap-x-6 @3xl:pl-0">
    <Metric className="w-20" name={closed ? "Held" : "To expiration"}
      value={known(closed ? days : summary.daysToExpiration, (value) => `${value}d`)}
      note={closed || days === null ? undefined : `${days}d in trade`} />
    <Metric className="w-24" name={entry !== null && entry < 0 ? "Entry credit" : "Entry debit"}
      value={known(entry, (cents) => money(Math.abs(cents)))}
      note={summary.maxLoss ? `Risk ${bound(summary.maxLoss)}` : undefined} />
    {closed || (summary.valueCents === null && exit !== null)
      ? <Metric className="w-24" name={exit !== null && exit < 0 ? "Exit debit" : "Exit credit"} value={known(exit, (cents) => money(Math.abs(cents)))} />
      : <Metric className="w-24" name="Value" value={known(summary.valueCents, money)}
        title={summary.markedAt === null ? undefined : `Marks from ${time(summary.markedAt)}`}
        note={old ? `${title(summary.markFeed!)} marks` : undefined} />}
    {!closed && <Metric className="w-20" name="Delta" value={known(summary.delta, (value) => grouped(value, 1))}
      note={summary.theta === null ? undefined : `Θ ${grouped(summary.theta, 0)} a day`} />}
    <Metric className="w-24" name={closed ? "Realized" : "Profit / loss"} value={known(profit, gain)}
      tone={profit === null || profit === 0 ? undefined : profit < 0 ? "neg" : "pos"}
      note={summary.profitLossPercent === null ? undefined
        : `${summary.profitLossPercent > 0 ? "+" : ""}${grouped(summary.profitLossPercent, 1)}% on ${entry !== null && entry < 0 ? "credit" : "debit"}`} />
  </dl>;
}

/** What is held, then the orders behind it, newest first. */
function Contents({ desk, ledger, position }: { desk: Desk; ledger: Ledger; position: TrackedPosition }) {
  const { contracts, orders } = position;
  const working = orders.filter(({ order }) => workingOrder(order));
  const sorted = [...orders].sort((a, b) =>
    Number(workingOrder(b.order)) - Number(workingOrder(a.order)) || (b.order.enteredAt ?? 0) - (a.order.enteredAt ?? 0));
  const closeOrder = (entry: PositionOrder) => {
    const apply = () => {
      const picks = entry.closingLegs.flatMap((leg) => {
        const contract = contracts?.find((held) => held.symbol === leg.symbol)?.contract;
        return contract ? [{ contract, quantity: leg.quantity, instruction: leg.instruction }] : [];
      });
      if (desk.startPositionOrders(position, [picks])) window.location.hash = builderHref(position.positionId);
    };
    if (desk.hasDraft(position.positionId)) desk.ask({ kind: "replaceTicket", apply });
    else apply();
  };
  return <>
    {contracts === null && <p className="border-t border-line px-8 py-2 text-warn">Some fills are unresolved, so what this position holds is unknown.</p>}
    {contracts !== null && contracts.length > 0 && <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 border-t border-line px-8 py-2">
      <span className="text-sm text-muted">Holds</span>
      {contracts.map((held) => <Badge key={held.symbol} tone={held.expired ? "muted" : held.quantity < 0 ? "neg" : "pos"} title={held.symbol}>
        {held.quantity < 0 ? "Short" : "Long"} {Math.abs(held.quantity)} · {optionLabel(held.symbol)}{held.expired ? " · Expired" : ""}
      </Badge>)}
    </div>}
    {working.some(({ role }) => role === "closing") && <p className="border-t border-line px-8 py-1.5 text-sm text-warn">
      This position already has a working closing order.
    </p>}
    {sorted.map((entry) => <OrderRow key={entry.order.orderId} order={entry.order} detail={entry} role={entry.role} now={desk.now()}
      actions={!terminalPosition(position) && <>
        <CancelAction desk={desk} order={entry.order} cancel={ledger.cancel} />
        {entry.closingLegs.length > 0 && orders.length > 1 && <Button variant="soft" disabled={!desk.canStartPositionOrder}
          title="Builds an order that closes what is still held of this one" onClick={() => closeOrder(entry)}>Close legs</Button>}
      </>} />)}
    {orders.length === 0 && <Empty className="border-t border-line">Add an order, or drop an unassigned order here.</Empty>}
  </>;
}

function Settings({ desk, ledger, position }: { desk: Desk; ledger: Ledger; position: TrackedPosition }) {
  const roles = (role: OrderRole) => position.orders.filter((entry) => entry.role === role).length;
  return <div className="grid gap-x-8 gap-y-3 border-t border-line px-8 py-3 @3xl:grid-cols-2">
    {terminalPosition(position) ? <Facts facts={[["Strategy", ledger.book?.strategies.find((strategy) => strategy.strategyId === position.strategyId)?.name ?? "Unassigned"]]} />
      : <Field label="Strategy" hint="Groups this position with others that trade the same plan." className="max-w-sm">
      <Select value={position.strategyId ?? ""} disabled={ledger.busy}
        onChange={(event) => {
          const request: SavePositionStrategyRequest = { positionId: position.positionId, strategyId: event.target.value || null };
          void ledger.perform(async () => {
            await desk.api.post<TrackedPosition>(routes.POSITION_STRATEGY, request);
          });
        }}>
        <StrategyOptions strategies={ledger.book?.strategies ?? []} />
      </Select>
    </Field>}
    <div className="max-w-sm"><Facts facts={[
      ["Created", time(position.createdAt)],
      ["Opening orders", String(roles("opening"))],
      ["Adjustments", String(roles("adjustment"))],
      ["Closing orders", String(roles("closing"))],
      ["Max profit at entry", known(position.summary.maxProfit, bound)],
      ["Max loss at entry", position.summary.maxLoss ? bound(position.summary.maxLoss) : UNKNOWN],
    ]} /></div>
  </div>;
}
