import { useCallback, useEffect, useState, type FormEvent } from "react";

import { HostError } from "../api";
import {
  routes,
  type AssignOrderRequest,
  type CreateTrackedPositionRequest,
  type ImportOrdersRequest,
  type ImportOrdersResponse,
  type OrderHistoryResponse,
  type OrderRole,
  type OrderSummary,
  type SavePositionStrategyRequest,
  type SaveStrategyRequest,
  type SaveStrategyAccountRequest,
  type SchwabAccounts,
  type Strategy,
  type TrackedPosition,
  type TradeMode,
} from "../api.gen";
import type { Desk } from "../desk";
import { easternTime, optionLabel, time, title } from "../format";
import { builderHref, pageHref, positionHref, settingsHref, usePositionFocus } from "../pages";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Checkbox, Field, Input, Select } from "../ui/Field";
import { Segmented } from "../ui/Segmented";
import { accountLabel } from "./AccountPicker";
import { OrderRow, workingOrder } from "./OrderRow";

const roles = ["opening", "adjustment", "closing"] as const;
const message = (error: unknown): string =>
  error instanceof HostError ? error.message : "The local host did not respond.";

function StrategyOptions({ strategies, empty = "Unassigned" }: { strategies: Strategy[]; empty?: string }) {
  return <>
    <option value="">{empty}</option>
    {strategies.map((strategy) =>
      <option key={strategy.strategyId} value={strategy.strategyId}>{strategy.name}</option>
    )}
  </>;
}

export function OrderMode({ desk }: { desk: Desk }) {
  const trade = desk.trade;
  return <div className="flex items-center justify-between gap-2">
    <span className="text-sm text-secondary">Trade mode</span>
    <Segmented label="Trade mode" value={trade.mode} onChange={(mode) => {
      if (mode !== trade.mode) desk.setTrade({ ...trade, mode, positionId: null, role: mode === "paper" ? null : trade.role });
    }}
      options={[{ value: "paper", name: "Paper" }, { value: "live", name: "Live" }]} />
  </div>;
}

export function TradeFields({ desk }: { desk: Desk }) {
  const [strategies, setStrategies] = useState<Strategy[]>([]);
  const [positions, setPositions] = useState<TrackedPosition[]>([]);
  const [positionError, setPositionError] = useState("");
  const [strategyError, setStrategyError] = useState("");
  const trade = desk.trade;
  const newPaperPosition = trade.mode === "paper" && !trade.positionId;
  const [expanded, setExpanded] = useState(() => newPaperPosition && !trade.strategyId);
  useEffect(() => {
    let active = true;
    void desk.api.get<Strategy[]>(routes.STRATEGIES).then(
      (data) => { if (active) setStrategies(data); },
      (failure: unknown) => { if (active) setStrategyError(message(failure)); },
    );
    void desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then(
      (data) => { if (active) setPositions(data); },
      (failure: unknown) => { if (active) setPositionError(message(failure)); },
    );
    return () => { active = false; };
  }, [desk]);
  const selectable = positions.filter((position) =>
    position.mode === trade.mode && position.symbol === desk.symbol
  );
  const attached = positions.find((position) => position.positionId === trade.positionId);
  const strategy = strategies.find((each) => each.strategyId === trade.strategyId);
  const tracking = trade.positionId ? attached?.name ?? trade.positionId
    : strategy?.name ?? (trade.mode === "paper" ? "New paper position" : "Assign after submit");
  return <>
  <details className="rounded-md border border-line" open={expanded}
    onToggle={(event) => setExpanded(event.currentTarget.open)}>
    <summary className="cursor-pointer wrap-anywhere px-2 py-1.5 text-sm">
      <span className="text-secondary">Track as</span> <strong>{tracking}</strong>
      {trade.role && <span className="text-muted"> · {title(trade.role)}</span>}
    </summary>
    <div className="flex flex-col gap-2 border-t border-line p-2">
      <Field label="Order role">
        <Select value={trade.role ?? ""}
          onChange={(event) => desk.setTrade({ ...trade, role: (event.target.value || null) as OrderRole | null })}>
          <option value="">{newPaperPosition ? "Opening (automatic)" : trade.positionId ? "Infer from legs" : "Assign later"}</option>
          {roles.map((role) => <option key={role} value={role} disabled={newPaperPosition && role !== "opening"}>{title(role)}</option>)}
        </Select>
      </Field>
    <Field label="Position">
      <Select value={trade.positionId ?? ""} onChange={(event) => {
        const chosen = selectable.find((position) => position.positionId === event.target.value);
        desk.setTrade({
          ...trade, positionId: chosen?.positionId ?? null,
          strategyId: chosen ? chosen.strategyId : trade.strategyId,
          role: !chosen && trade.mode === "paper" ? null : trade.role,
        });
      }}>
        <option value="">{trade.mode === "paper" ? "Create on submit" : "Assign later"}</option>
        {trade.positionId && !selectable.some((position) => position.positionId === trade.positionId) &&
          <option value={trade.positionId}>{trade.positionId}</option>}
        {selectable.map((position) =>
          <option key={position.positionId} value={position.positionId}>{position.name} · {title(position.state)} · {position.positionId.slice(4, 12)}</option>
        )}
      </Select>
    </Field>
    {!trade.positionId && <a href={pageHref("positions")} className="self-start text-accent underline">Create a position</a>}
    <Field label="Strategy" hint={newPaperPosition ? "Required for a new paper position" : undefined}>
      <Select value={trade.strategyId ?? ""} disabled={trade.positionId !== null}
        aria-required={newPaperPosition}
        onChange={(event) => desk.setTrade({ ...trade, strategyId: event.target.value || null })}>
        <StrategyOptions strategies={strategies} empty={newPaperPosition ? "Select a strategy" : undefined} />
      </Select>
    </Field>
    {newPaperPosition && !strategies.length && <a href={settingsHref("strategies")} className="self-start text-accent underline">Create a strategy</a>}
    </div>
  </details>
  {positionError && <Callout tone="warn">Position names unavailable. {positionError}</Callout>}
  {strategyError && <Callout tone="warn">Strategies unavailable. {strategyError}</Callout>}
  </>;
}

export function StrategySettings({ desk }: { desk: Desk }) {
  const [strategies, setStrategies] = useState<Strategy[] | null>(null);
  const [positions, setPositions] = useState<TrackedPosition[] | null>(null);
  const [accounts, setAccounts] = useState<SchwabAccounts | null>(null);
  const [accountsError, setAccountsError] = useState("");
  const connected = desk.token?.connected === true && !desk.tokenUnknown;
  const [editing, setEditing] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void desk.api.get<Strategy[]>(routes.STRATEGIES).then(
      (data) => { if (active) setStrategies(data); },
      (failure: unknown) => { if (active) setError(message(failure)); },
    );
    void desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS).then(
      (data) => { if (active) setPositions(data); },
      () => {},
    );
    return () => { active = false; };
  }, [desk]);

  const loadAccounts = useCallback((active: () => boolean = () => true) =>
    desk.api.get<SchwabAccounts>(routes.SCHWAB_ACCOUNTS).then(
      (data) => { if (active()) { setAccounts(data); setAccountsError(""); } },
      (failure: unknown) => { if (active()) setAccountsError(message(failure)); },
    ), [desk]);
  useEffect(() => {
    if (!connected) return;
    let active = true;
    void loadAccounts(() => active);
    return () => { active = false; };
  }, [loadAccounts, connected]);

  const save = async (request: () => Promise<Strategy>): Promise<boolean> => {
    setBusy(true);
    setError("");
    try {
      const saved = await request();
      setStrategies((old) => [
        ...(old ?? []).filter((strategy) => strategy.strategyId !== saved.strategyId), saved,
      ].sort((a, b) => a.name.localeCompare(b.name)));
      return true;
    } catch (failure) {
      setError(message(failure));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const saveName = async (event: FormEvent) => {
    event.preventDefault();
    const request: SaveStrategyRequest = { strategyId: editing, name };
    if (await save(() => desk.api.post<Strategy>(routes.STRATEGIES, request))) {
      setName("");
      setEditing(null);
    }
  };
  const mapAccount = async (strategyId: string, accountId: string | null) => {
    const request: SaveStrategyAccountRequest = {
      strategyId, account: accountId ? { kind: "linked", accountId } : { kind: "default" },
    };
    await save(async () => {
      try {
        return await desk.api.post<Strategy>(routes.STRATEGY_ACCOUNT, request);
      } catch (failure) {
        if (!(failure instanceof HostError && failure.rejected)) {
          try { setStrategies(await desk.api.get<Strategy[]>(routes.STRATEGIES)); }
          catch { setStrategies(null); }
        }
        throw failure;
      } finally {
        const trade = desk.trade;
        if (trade.mode === "live" && !trade.positionId && trade.strategyId === strategyId) {
          desk.invalidateReview("The strategy's account may have changed. Review the order again.");
        }
      }
    });
  };
  const linked = connected ? accounts?.accounts ?? [] : [];
  const defaultAccount = linked.find((account) => account.id === accounts?.defaultId);

  const nameForm = (renaming: boolean) =>
      <form onSubmit={(event) => void saveName(event)} className="flex flex-wrap items-end gap-2">
        <Field label="Strategy name">
          <Input required maxLength={120} value={name} onChange={(event) => setName(event.target.value)} />
        </Field>
        <Button variant="primary" type="submit" disabled={busy || !name.trim() || !strategies}>
          {renaming ? "Save name" : "Create strategy"}
        </Button>
        {renaming && <Button type="button" onClick={() => { setEditing(null); setName(""); }}>Cancel</Button>}
      </form>;
  return <Card label="Strategies" className="max-w-5xl">
      <CardHeader title="Strategies" note={strategies?.length} />
      <p className="px-3 pb-3 text-sm text-secondary">A strategy account applies to new Live orders and positions. Existing positions keep their account.</p>
      {!editing && <div className="px-3 pb-3">{nameForm(false)}</div>}
      {error && <Callout role="alert" tone="warn">{error}</Callout>}
      {accountsError && connected && <Callout role="alert" tone="warn">
        <p>{accountsError}</p>
        <Button onClick={() => { setAccountsError(""); void loadAccounts(); }}>Retry accounts</Button>
      </Callout>}
      {!connected && <p className="px-3 pb-2 text-sm text-muted">Connect to <a href={settingsHref("schwab")} className="text-accent underline">Schwab</a> to map a linked account.</p>}
      {connected && !accounts && !accountsError && <p role="status" className="px-3 pb-2 text-sm text-muted">Loading Schwab accounts…</p>}
      {connected && accounts?.accounts.length === 0 && <p className="px-3 pb-2 text-sm text-muted">Schwab returned no linked accounts.</p>}
      {strategies?.map((strategy) => {
        const used = positions?.filter((position) => position.strategyId === strategy.strategyId);
        const active = used?.filter((position) => !terminalPosition(position)).length;
        return <div key={strategy.strategyId} className="border-t border-line px-3 py-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <strong className="wrap-anywhere">{strategy.name}</strong>
            <div className="flex flex-wrap items-center gap-2">
              {active !== undefined && <Badge>{active} active · {used?.length} total</Badge>}
              <Select className="w-auto max-w-full" aria-label={`Schwab account for ${strategy.name}`}
                value={strategy.accountId ?? ""} disabled={busy || (!linked.length && !strategy.accountId)}
                onChange={(event) => void mapAccount(strategy.strategyId, event.target.value || null)}>
                <option value="">{defaultAccount?.lastFour
                  ? `Use default (ending in ${defaultAccount.lastFour})` : "Use default account"}</option>
                {strategy.accountId && !linked.some((account) => account.id === strategy.accountId) &&
                  <option value={strategy.accountId} disabled>{accounts && connected ? "Unavailable mapped account" : "Mapped account"}</option>}
                {linked.map((account, index) => <option key={account.id} value={account.id}>{accountLabel(account.lastFour, index)}</option>)}
              </Select>
              <Button variant="soft" disabled={busy} aria-expanded={editing === strategy.strategyId}
                onClick={() => { setEditing(strategy.strategyId); setName(strategy.name); }}>Rename</Button>
            </div>
          </div>
          {editing === strategy.strategyId && <div className="mt-2">{nameForm(true)}</div>}
        </div>;
      })}
      {strategies?.length === 0 && <Empty>Create a strategy to label and track related positions.</Empty>}
      {strategies === null && !error && <Empty>Loading strategies…</Empty>}
      {strategies === null && error && <div className="px-3 py-2">
        <Button disabled={busy} onClick={() => {
          setBusy(true);
          void desk.api.get<Strategy[]>(routes.STRATEGIES).then(
            (data) => { setStrategies(data); setError(""); },
            (failure: unknown) => setError(message(failure)),
          ).finally(() => setBusy(false));
        }}>Reload strategies</Button>
      </div>}
    </Card>;
}

type Book = { positions: TrackedPosition[]; strategies: Strategy[]; orders: OrderSummary[] };
type OrderFilter = "all" | "working" | "filled" | "unassigned";
type PositionFilter = "all" | "active" | "closed";

const terminalPosition = (position: TrackedPosition): boolean =>
  position.state === "closed" || position.state === "expired" || position.state === "unfilled";
const canAssign = (order: OrderSummary): boolean =>
  !order.positionId && (order.tradeMode === "live" || order.status === "filled");

export function TradeLedger({ desk, page }: { desk: Desk; page: "positions" | "orders" }) {
  const ordersPage = page === "orders";
  const focusedId = usePositionFocus();
  const [loaded, setLoaded] = useState<{ book: Book; revision: number } | null>(null);
  const book = loaded?.book ?? null;
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [notice, setNotice] = useState("");
  const [revision, reload] = useState(0);
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState<OrderFilter>("all");
  const [positionFilter, setPositionFilter] = useState<PositionFilter>("all");
  const [modeFilter, setModeFilter] = useState<"all" | TradeMode>("all");
  const [symbolFilter, setSymbolFilter] = useState("");
  const [showForm, setShowForm] = useState(false);
  const [assigning, setAssigning] = useState<string | null>(null);
  const [newPosition, setNewPosition] = useState<CreateTrackedPositionRequest>({
    name: "", symbol: "", mode: "paper", strategyId: null,
  });
  const today = easternTime(desk.now()).date;
  const [from, setFrom] = useState(today);
  const [to, setTo] = useState("");
  useEffect(() => {
    let active = true;
    let reading = false;
    const read = async () => {
      if (reading) return;
      reading = true;
      try {
        const [positions, strategies, history] = await Promise.all([
          desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS),
          desk.api.get<Strategy[]>(routes.STRATEGIES),
          desk.api.get<OrderHistoryResponse>(routes.ORDER_HISTORY, { limit: 1000 }),
        ]);
        if (active) {
          setLoaded({ book: { positions, strategies, orders: history.orders }, revision });
          setLoadError("");
        }
      } catch (error) {
        if (active) setLoadError(message(error));
      } finally {
        reading = false;
      }
    };
    void read();
    const timer = window.setInterval(() => void read(), 5000);
    return () => { active = false; window.clearInterval(timer); };
  }, [desk, revision]);

  const refresh = () => reload((old) => old + 1);
  const perform = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setActionError("");
    setNotice("");
    try {
      await action();
      refresh();
    } catch (error) {
      setActionError(message(error));
    } finally {
      setBusy(false);
    }
  };
  const assign = (orderId: string, positionId: string, role: OrderRole | null) => perform(async () => {
    const request: AssignOrderRequest = { orderId, positionId, role };
    await desk.api.post<TrackedPosition>(routes.ASSIGN_ORDER, request);
    setAssigning(null);
    setNotice("Order assigned.");
  });
  const cancel = (order: OrderSummary) => desk.ask({ kind: "cancel", orderId: order.orderId, order, refresh });
  const orders = book?.orders.filter((order) => {
    if (!ordersPage) return canAssign(order);
    if (modeFilter !== "all" && order.tradeMode !== modeFilter) return false;
    if (!order.ticket.symbol.toUpperCase().includes(symbolFilter.trim().toUpperCase())) return false;
    if (filter === "unassigned") return canAssign(order);
    if (filter === "working") return workingOrder(order);
    return filter !== "filled" || order.status === "filled";
  }).sort((a, b) => Number(workingOrder(b)) - Number(workingOrder(a))) ?? [];
  const positions = book?.positions.filter((position) => focusedId ? position.positionId === focusedId
    : positionFilter === "all" || terminalPosition(position) === (positionFilter === "closed"))
    .sort((a, b) => Number(terminalPosition(a)) - Number(terminalPosition(b))) ?? [];
  const workingCount = book?.orders.filter(workingOrder).length ?? 0;
  const orderList = orders.map((order) => {
    const position = book?.positions.find((each) => each.positionId === order.positionId);
    return <div key={order.orderId} draggable={!ordersPage && !busy && canAssign(order)}
      onDragStart={(event) => {
        event.dataTransfer.setData("text/griddle-order", order.orderId);
        event.dataTransfer.effectAllowed = "move";
      }}>
      <OrderRow order={order} role={order.orderRole}
        context={position && <a className="text-accent underline"
          href={positionHref(position.positionId)}>{position.name}</a>}
        actions={<>
          <CancelAction desk={desk} order={order} cancel={cancel} />
          {canAssign(order) && <Button aria-expanded={assigning === order.orderId}
            onClick={() => setAssigning(assigning === order.orderId ? null : order.orderId)}>Assign…</Button>}
        </>} />
      {assigning === order.orderId && <AssignForm order={order} positions={book?.positions ?? []} busy={busy}
        assign={(positionId, role) => void assign(order.orderId, positionId, role)} />}
    </div>;
  });

  return <div className="flex flex-col gap-gutter" aria-busy={loaded?.revision !== revision && !loadError}>
    {loadError && <Callout tone="warn" role="alert">{loadError}{book && " The displayed data may be out of date."}</Callout>}
    {actionError && <Callout tone="warn" role="alert">{actionError}</Callout>}
    {notice && <Callout tone="info" role="status">{notice}</Callout>}
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-2">
        {ordersPage ? <>
          <Segmented label="Show orders" value={filter} onChange={setFilter} options={[
            { value: "all", name: "All orders" }, { value: "working", name: book ? `Working (${workingCount})` : "Working" },
            { value: "filled", name: "Filled" }, { value: "unassigned", name: "Unassigned" },
          ]} />
          <Input className="w-32" type="search" placeholder="Symbol" aria-label="Filter orders by symbol"
            value={symbolFilter} onChange={(event) => setSymbolFilter(event.target.value)} />
          <Select className="w-auto" aria-label="Filter orders by trade mode" value={modeFilter}
            onChange={(event) => setModeFilter(event.target.value as "all" | TradeMode)}>
            <option value="all">Paper and Live</option><option value="paper">Paper</option><option value="live">Live</option>
          </Select>
        </> : focusedId ? <a href={pageHref("positions")} className="px-2 text-accent underline">All positions</a>
          : <Segmented label="Show positions" value={positionFilter} onChange={setPositionFilter} options={[
            { value: "all", name: "All positions" }, { value: "active", name: "Active" }, { value: "closed", name: "Closed" },
          ]} />}
        <Button className="ml-auto" variant={ordersPage ? "secondary" : "primary"} aria-expanded={showForm}
          onClick={() => setShowForm(!showForm)}>{ordersPage ? "Import orders" : "Create position"}</Button>
      </div>
    </Card>
    {showForm && (ordersPage ? <Card label="Import Schwab orders">
      <CardHeader title="Import Schwab orders" />
      <form className="flex flex-wrap items-end gap-2 px-3 pb-3" onSubmit={(event) => {
        event.preventDefault();
        void perform(async () => {
          const request: ImportOrdersRequest = { from, to: to || null };
          const imported = await desk.api.post<ImportOrdersResponse>(routes.IMPORT_ORDERS, request);
          setNotice(`${imported.orders.length} orders synced.${imported.skipped ? ` ${imported.skipped} skipped.` : ""}${imported.truncated ? " Narrow the date range for remaining orders." : ""}`);
          setShowForm(false);
        });
      }}>
        <Field label="From (ET)"><Input type="date" required max={to || today} value={from} onChange={(event) => setFrom(event.target.value)} /></Field>
        <Field label="Through (ET)" hint="Leave blank for today"><Input type="date" min={from} max={today} value={to} onChange={(event) => setTo(event.target.value)} /></Field>
        <Button variant="primary" type="submit" disabled={busy || !desk.token?.connected}>Import selected dates</Button>
        <Button type="button" onClick={() => setShowForm(false)}>Back</Button>
      </form>
    </Card> : <Card label="Create position">
      <CardHeader title="Create position" />
      <form className="grid grid-cols-2 items-end gap-2 px-3 pb-3 @4xl:grid-cols-4" onSubmit={(event) => {
        event.preventDefault();
        void perform(async () => {
          const created = await desk.api.post<TrackedPosition>(routes.TRACKED_POSITIONS, newPosition);
          if (focusedId) window.location.hash = positionHref(created.positionId);
          setNewPosition({ ...newPosition, name: "" });
          setPositionFilter("all");
          setShowForm(false);
          setNotice("Position created.");
        });
      }}>
        <Field label="Position name"><Input required maxLength={120} value={newPosition.name}
          onChange={(event) => setNewPosition({ ...newPosition, name: event.target.value })} /></Field>
        <Field label="Underlying"><Input required value={newPosition.symbol}
          onChange={(event) => setNewPosition({ ...newPosition, symbol: event.target.value })} /></Field>
        <Field label="Trade mode"><Select value={newPosition.mode}
          onChange={(event) => setNewPosition({ ...newPosition, mode: event.target.value as TradeMode })}>
          <option value="paper">Paper</option><option value="live">Live</option>
        </Select></Field>
        <Field label="Strategy"><Select value={newPosition.strategyId ?? ""}
          onChange={(event) => setNewPosition({ ...newPosition, strategyId: event.target.value || null })}>
          <StrategyOptions strategies={book?.strategies ?? []} />
        </Select></Field>
        <div className="col-span-full flex gap-2">
          <Button variant="primary" type="submit" disabled={busy || !newPosition.name.trim() || !newPosition.symbol.trim()}>Save position</Button>
          <Button type="button" onClick={() => setShowForm(false)}>Back</Button>
        </div>
      </form>
    </Card>)}
    {!ordersPage && book && <div className="grid items-start gap-gutter @5xl:grid-cols-2">
      {positions.map((position) => <PositionCard key={position.positionId} desk={desk} position={position} strategies={book.strategies}
        busy={busy} onAssign={(id) => void assign(id, position.positionId, null)} onCancel={cancel}
        onStrategy={(strategyId) => void perform(async () => {
          const request: SavePositionStrategyRequest = { positionId: position.positionId, strategyId };
          await desk.api.post<TrackedPosition>(routes.POSITION_STRATEGY, request);
        })} />)}
      {!positions.length && <Card className="col-span-full"><Empty>{book.positions.length || focusedId
        ? "No positions match this view." : "Create a position to group related orders."}</Empty></Card>}
    </div>}
    {ordersPage && book && <Card label="Order history">
      <CardHeader title="Order history" note={orders.length}>
        <Button variant="soft" onClick={refresh}>Refresh</Button>
      </CardHeader>
      {orderList.length ? orderList : <Empty>No orders match this view.</Empty>}
    </Card>}
    {!ordersPage && orders.length > 0 && <Card>
      <details>
        <summary className="cursor-pointer px-3 py-2 font-medium">Unassigned orders · {orders.length}</summary>
        {orderList}
      </details>
    </Card>}
    {book === null && !loadError && <Card><Empty>{ordersPage ? "Loading orders…" : "Loading positions…"}</Empty></Card>}
  </div>;
}

function AssignForm({ order, positions, busy, assign }: {
  order: OrderSummary; positions: TrackedPosition[]; busy: boolean;
  assign: (positionId: string, role: OrderRole | null) => void;
}) {
  const [target, setTarget] = useState("");
  const [role, setRole] = useState<OrderRole | null>(null);
  const eligible = positions.filter((position) => position.mode === order.tradeMode && position.symbol === order.ticket.symbol);
  if (!eligible.length) return <p className="bg-raised px-3 py-2 text-sm text-secondary">
    No matching position. <a href={pageHref("positions")} className="text-accent underline">Create a position</a>
  </p>;
  return <form className="flex flex-wrap items-end gap-2 bg-raised px-3 py-2" onSubmit={(event) => {
    event.preventDefault();
    if (eligible.some((position) => position.positionId === target)) assign(target, role);
  }}>
    <Field label="Assign to"><Select value={target} onChange={(event) => setTarget(event.target.value)}>
      <option value="">Select a position</option>
      {eligible.map((position) => <option key={position.positionId} value={position.positionId}>{position.name}</option>)}
    </Select></Field>
    <Field label="Assign as"><Select value={role ?? ""} onChange={(event) => setRole((event.target.value || null) as OrderRole | null)}>
      <option value="">Keep or infer role</option>
      {roles.map((each) => <option key={each} value={each}>{title(each)}</option>)}
    </Select></Field>
    <Button type="submit" disabled={!target || busy}>Assign order</Button>
  </form>;
}

function CancelAction({ desk, order, cancel }: { desk: Desk; order: OrderSummary; cancel: (order: OrderSummary) => void }) {
  return order.cancelable
    ? <Button variant="soft" disabled={!desk.canCancel(order)} onClick={() => cancel(order)}>Cancel order</Button> : null;
}

function PositionCard({ desk, position, strategies, busy, onAssign, onCancel, onStrategy }: {
  desk: Desk;
  position: TrackedPosition;
  strategies: Strategy[];
  busy: boolean;
  onAssign: (id: string) => void;
  onCancel: (order: OrderSummary) => void;
  onStrategy: (id: string | null) => void;
}) {
  const [drop, setDrop] = useState(false);
  const [chosen, setChosen] = useState<string[]>([]);
  const contracts = position.contracts ?? [];
  const picks = contracts.flatMap((leg) => leg.contract && leg.closingLeg &&
    (chosen.length === 0 || chosen.includes(leg.symbol))
      ? [{ contract: leg.contract, instruction: leg.closingLeg.instruction, quantity: leg.closingLeg.quantity }]
      : []);
  const open = (role: OrderRole | null) => {
    const apply = () => {
      if (desk.startPositionOrder(position, role, role === "closing" ? picks : [])) {
        window.location.hash = builderHref(position.positionId);
      }
    };
    if (desk.legs.length > 0 || desk.ticket.kind !== "editing") desk.ask({ kind: "replaceTicket", apply });
    else apply();
  };
  const canDrop = (types: readonly string[]) => !busy && types.includes("text/griddle-order");
  const live = position.mode === "live";
  const active = position.orders.filter(({ order }) => workingOrder(order));
  const history = position.orders.filter(({ order }) => !workingOrder(order));
  const strategy = strategies.find((each) => each.strategyId === position.strategyId);
  return <Card label={position.name} className={drop ? "inset-ring-2 inset-ring-accent" : undefined}
    onDragOver={(event) => {
      if (canDrop(event.dataTransfer.types)) { event.preventDefault(); setDrop(true); }
    }}
    onDragLeave={(event) => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDrop(false);
    }}
    onDrop={(event) => {
      event.preventDefault();
      setDrop(false);
      const id = event.dataTransfer.getData("text/griddle-order");
      if (id && !busy) onAssign(id);
    }}>
    <div className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2 px-3 pt-3 pb-2">
      <div className="min-w-0 flex-1 basis-48">
        <h2 className="wrap-anywhere text-lg font-semibold">{position.name}</h2>
        <p className="mt-0.5 flex flex-wrap items-baseline gap-x-2 text-sm text-secondary">
          <span className="font-medium">{position.symbol}</span>
          {strategy && <span>{strategy.name}</span>}
          <span className="text-muted">Created {time(position.createdAt)}</span>
        </p>
      </div>
      <div className="flex flex-wrap gap-1">
        <Badge tone={live ? "warn" : "info"}>{title(position.mode)}</Badge>
        <Badge tone={position.state === "open" ? "pos" : position.state === "pending" ? "warn" : "muted"}>{title(position.state)}</Badge>
      </div>
    </div>
    <div className="flex flex-wrap gap-2 px-3 pb-3">
      <Button variant="soft" disabled={!desk.canStartPositionOrder} onClick={() => open(null)}>{live ? "Add live order" : "Add order"}</Button>
      <Button disabled={!desk.canStartPositionOrder || picks.length < 1 || picks.length > 4}
        onClick={() => open("closing")}>{live ? "Close live" : "Close"} {chosen.length === 0 ? "all" : `${picks.length} selected`}</Button>
    </div>
    {contracts.length > 0 && <div className="border-t border-line bg-raised/35 px-3 py-2">
      <p className="font-medium">Remaining contracts</p>
      {contracts.length > 4 && <p className="text-muted">Select up to four contracts to close per order.</p>}
      {contracts.map((leg) => <Checkbox key={leg.symbol}
        label={`${leg.quantity < 0 ? "Short" : "Long"} ${Math.abs(leg.quantity)} · ${optionLabel(leg.symbol)}${leg.expired ? " · Expired" : ""}`}
        checked={chosen.includes(leg.symbol)} disabled={!leg.closingLeg || !leg.contract}
        onChange={(event) => setChosen(event.target.checked ? [...chosen, leg.symbol] : chosen.filter((symbol) => symbol !== leg.symbol))} />)}
    </div>}
    {position.contracts === null && <p className="px-3 pb-2 text-muted">Some executions are unresolved.</p>}
    {active.length > 0 && <>
      <p className="border-t border-line px-3 py-2 font-medium">Working orders</p>
      {active.some(({ role }) => role === "closing") && <p className="px-3 pb-2 text-xs text-warn">
        This position already has a working closing order.
      </p>}
      {active.map(({ role, order }) => <OrderRow key={order.orderId} order={order} role={role}
        actions={<CancelAction desk={desk} order={order} cancel={onCancel} />} />)}
    </>}
    {history.length > 0 && <details className="border-t border-line">
      <summary className="cursor-pointer px-3 py-2 font-medium">Order history · {history.length}</summary>
      {history.map(({ role, order }) => <OrderRow key={order.orderId} order={order} role={role} />)}
    </details>}
    {position.orders.length === 0 && <p className="border-t border-line px-3 py-2 text-muted">Add an order or drop an unassigned order here.</p>}
    <details className="border-t border-line">
      <summary className="cursor-pointer px-3 py-2 text-sm text-secondary">Position settings</summary>
      <div className="flex flex-wrap items-end gap-2 px-3 pb-3">
        <Field label="Strategy"><Select value={position.strategyId ?? ""} disabled={busy}
          onChange={(event) => onStrategy(event.target.value || null)}>
          <StrategyOptions strategies={strategies} />
        </Select></Field>
        <code className="wrap-anywhere text-xs text-muted">{position.positionId}</code>
      </div>
    </details>
  </Card>;
}
