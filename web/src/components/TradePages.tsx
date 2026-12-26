import { useEffect, useState, type FormEvent } from "react";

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
  type Strategy,
  type TrackedPosition,
  type TradeMode,
} from "../api.gen";
import type { Desk } from "../desk";
import { easternTime, instructionName, known, price, title, UNKNOWN } from "../format";
import { pageHref } from "../pages";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Checkbox, Field, Input, Select } from "../ui/Field";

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

export function TradeFields({ desk }: { desk: Desk }) {
  const [strategies, setStrategies] = useState<Strategy[]>([]);
  const [positions, setPositions] = useState<TrackedPosition[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    void Promise.all([
      desk.api.get<Strategy[]>(routes.STRATEGIES),
      desk.api.get<TrackedPosition[]>(routes.TRACKED_POSITIONS),
    ]).then(([names, tracked]) => {
      if (!active) return;
      setStrategies(names);
      setPositions(tracked);
    }, (failure: unknown) => {
      if (active) setError(message(failure));
    });
    return () => { active = false; };
  }, [desk]);
  const trade = desk.trade;
  const newPaperPosition = trade.mode === "paper" && !trade.positionId;
  const selectable = positions.filter((position) =>
    position.mode === trade.mode && position.symbol === desk.symbol
  );
  return <>
    <div className="grid grid-cols-2 gap-2">
      <Field label="Trade mode">
        <Select value={trade.mode} onChange={(event) => {
          const mode = event.target.value as TradeMode;
          desk.setTrade({ ...trade, mode, positionId: null, role: mode === "paper" ? null : trade.role });
        }}>
          <option value="paper">Paper</option>
          <option value="live">Live</option>
        </Select>
      </Field>
      <Field label="Order role">
        <Select value={trade.role ?? ""}
          onChange={(event) => desk.setTrade({ ...trade, role: (event.target.value || null) as OrderRole | null })}>
          <option value="">{newPaperPosition ? "Opening (automatic)" : trade.positionId ? "Infer from legs" : "Assign later"}</option>
          {roles.map((role) => <option key={role} value={role} disabled={newPaperPosition && role !== "opening"}>{title(role)}</option>)}
        </Select>
      </Field>
    </div>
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
    {newPaperPosition && !strategies.length && <a href={pageHref("strategies")} className="self-start text-accent underline">Create a strategy</a>}
    {error && <Callout tone="warn">{error}</Callout>}
  </>;
}

export function StrategiesPage({ desk }: { desk: Desk }) {
  const [strategies, setStrategies] = useState<Strategy[] | null>(null);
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
    return () => { active = false; };
  }, [desk]);

  const save = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      const request: SaveStrategyRequest = { strategyId: editing, name };
      const saved = await desk.api.post<Strategy>(routes.STRATEGIES, request);
      setStrategies((old) => [
        ...(old ?? []).filter((strategy) => strategy.strategyId !== saved.strategyId), saved,
      ].sort((a, b) => a.name.localeCompare(b.name)));
      setName("");
      setEditing(null);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  };
  return <>
    <Card>
      <CardHeader title={editing ? "Rename strategy" : "Create strategy"} />
      <form onSubmit={(event) => void save(event)} className="flex flex-wrap items-end gap-2 px-3 pb-3">
        <Field label="Strategy name">
          <Input required maxLength={120} value={name} onChange={(event) => setName(event.target.value)} />
        </Field>
        <Button variant="primary" type="submit" disabled={busy || !name.trim()}>
          {editing ? "Save name" : "Create strategy"}
        </Button>
        {editing && <Button type="button" onClick={() => { setEditing(null); setName(""); }}>Cancel</Button>}
      </form>
      {error && <Callout role="alert" tone="warn">{error}</Callout>}
    </Card>
    <Card>
      {strategies?.map((strategy) => <div key={strategy.strategyId}
        className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-3 py-2">
        <div className="min-w-0">
          <strong className="block">{strategy.name}</strong>
          <code className="wrap-anywhere text-xs text-muted">{strategy.strategyId}</code>
        </div>
        <Button disabled={busy} onClick={() => { setEditing(strategy.strategyId); setName(strategy.name); }}>Rename</Button>
      </div>)}
      {strategies?.length === 0 && <Empty>Create a strategy to label and track related positions.</Empty>}
      {strategies === null && !error && <Empty>Loading strategies…</Empty>}
    </Card>
  </>;
}

type Book = { positions: TrackedPosition[]; strategies: Strategy[]; orders: OrderSummary[] };

type OrderFilter = "all" | "assigned" | "unassigned";

export function TradeLedger({ desk, page }: { desk: Desk; page: "positions" | "orders" }) {
  const ordersPage = page === "orders";
  const [loaded, setLoaded] = useState<{ book: Book; revision: number } | null>(null);
  const book = loaded?.book ?? null;
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [notice, setNotice] = useState("");
  const [revision, reload] = useState(0);
  const [busy, setBusy] = useState(false);
  const [assignRole, setAssignRole] = useState<OrderRole | null>(null);
  const [filter, setFilter] = useState<OrderFilter>("all");
  const [target, setTarget] = useState("");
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

  const perform = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setActionError("");
    setNotice("");
    try {
      await action();
      reload((old) => old + 1);
    } catch (error) {
      setActionError(message(error));
    } finally {
      setBusy(false);
    }
  };
  const assign = (orderId: string, positionId: string) => perform(async () => {
    const request: AssignOrderRequest = { orderId, positionId, role: assignRole };
    await desk.api.post<TrackedPosition>(routes.ASSIGN_ORDER, request);
    setNotice("Order assigned.");
  });
  const canAssign = (order: OrderSummary) => !order.positionId &&
    (order.tradeMode === "live" || order.status === "filled");
  const orders = book?.orders.filter((order) => {
    if (!ordersPage || filter === "unassigned") return canAssign(order);
    if (filter === "assigned") return order.positionId !== null;
    return true;
  }) ?? [];
  return <div className="flex flex-col gap-gutter" aria-busy={loaded?.revision !== revision && !loadError}>
    {loadError && <Callout tone="warn" role="alert">{loadError}</Callout>}
    {actionError && <Callout tone="warn" role="alert">{actionError}</Callout>}
    {notice && <Callout tone="info" role="status">{notice}</Callout>}
    {ordersPage ? (
      <Card>
        <CardHeader title="Import Schwab orders" />
        <form className="flex flex-wrap items-end gap-2 px-3 pb-3" onSubmit={(event) => {
          event.preventDefault();
          void perform(async () => {
            const request: ImportOrdersRequest = { from, to: to || null };
            const imported = await desk.api.post<ImportOrdersResponse>(routes.IMPORT_ORDERS, request);
            setNotice(`${imported.orders.length} orders synced.${imported.skipped ? ` ${imported.skipped} skipped.` : ""}${imported.truncated ? " Narrow the date range for remaining orders." : ""}`);
          });
        }}>
          <Field label="From (ET)"><Input type="date" required max={to || today} value={from} onChange={(event) => setFrom(event.target.value)} /></Field>
          <Field label="Through (ET)" hint="Leave blank for today"><Input type="date" min={from} max={today} value={to} onChange={(event) => setTo(event.target.value)} /></Field>
          <Button variant="primary" type="submit" disabled={busy || !desk.token?.connected}>Import orders</Button>
        </form>
      </Card>
    ) : (
      <Card>
        <CardHeader title="Create position">
          <a href={pageHref("orders")} className="text-accent underline">Orders</a>
        </CardHeader>
        <form className="grid grid-cols-2 items-end gap-2 px-3 pb-3" onSubmit={(event) => {
          event.preventDefault();
          void perform(async () => {
            const created = await desk.api.post<TrackedPosition>(routes.TRACKED_POSITIONS, newPosition);
            setTarget(created.positionId);
            setNewPosition({ ...newPosition, name: "" });
            setNotice("Position created.");
          });
        }}>
          <Field label="Position name"><Input required maxLength={120} value={newPosition.name}
            onChange={(event) => setNewPosition({ ...newPosition, name: event.target.value })} /></Field>
          <Field label="Underlying"><Input required value={newPosition.symbol}
            onChange={(event) => setNewPosition({ ...newPosition, symbol: event.target.value })} /></Field>
          <Field label="Trade mode"><Select value={newPosition.mode}
            onChange={(event) => setNewPosition({ ...newPosition, mode: event.target.value as TradeMode })}>
            <option value="live">Live</option><option value="paper">Paper</option>
          </Select></Field>
          <Field label="Strategy"><Select value={newPosition.strategyId ?? ""}
            onChange={(event) => setNewPosition({ ...newPosition, strategyId: event.target.value || null })}>
            <StrategyOptions strategies={book?.strategies ?? []} />
          </Select></Field>
          <Button className="col-span-2 justify-self-start" type="submit" disabled={busy || !newPosition.name.trim() || !newPosition.symbol.trim()}>
            Create position
          </Button>
        </form>
      </Card>
    )}
    <Card>
      <CardHeader title={ordersPage ? "Order history" : "Unassigned orders"} note={book ? orders.length : undefined} />
      <div className="flex flex-wrap items-end gap-2 px-3 pb-2">
        {ordersPage && <Field label="Show orders">
          <Select value={filter} onChange={(event) => setFilter(event.target.value as OrderFilter)}>
            <option value="all">All orders</option>
            <option value="unassigned">Unassigned</option>
            <option value="assigned">Assigned</option>
          </Select>
        </Field>}
        <Field label="Assign to"><Select value={target} onChange={(event) => setTarget(event.target.value)}>
          <option value="">Select a position</option>
          {book?.positions.map((position) =>
            <option key={position.positionId} value={position.positionId}>{position.name} · {position.symbol} · {title(position.mode)}</option>)}
        </Select></Field>
        <Field label="Assign as"><Select value={assignRole ?? ""} onChange={(event) => setAssignRole((event.target.value || null) as OrderRole | null)}>
          <option value="">Use order role or infer</option>
          {roles.map((role) => <option key={role} value={role}>{title(role)}</option>)}
        </Select></Field>
        {ordersPage && <a href={pageHref("positions")} className="self-end text-accent underline">Create a position</a>}
      </div>
      {orders.map((order) => <div key={order.orderId} draggable={!ordersPage && !busy && canAssign(order)}
        onDragStart={(event) => { event.dataTransfer.setData("text/griddle-order", order.orderId); event.dataTransfer.effectAllowed = "move"; }}
        className="flex flex-wrap items-center justify-between gap-2 border-t border-line px-3 py-2">
        <div className="min-w-0">
          <OrderDetails order={order} />
          <div className="flex flex-wrap gap-2 text-xs text-secondary">
            <span>{title(order.tradeMode)}</span>
            {order.orderRole && <span>{title(order.orderRole)}</span>}
            {order.strategyId && <span>{book?.strategies.find((strategy) => strategy.strategyId === order.strategyId)?.name ?? order.strategyId}</span>}
            {order.positionId && <span title={order.positionId}>
              {book?.positions.find((position) => position.positionId === order.positionId)?.name ?? order.positionId}
            </span>}
          </div>
        </div>
        {canAssign(order) && <Button disabled={!target || busy} onClick={() => void assign(order.orderId, target)}>Assign order</Button>}
      </div>)}
      {book && !orders.length && <Empty>{ordersPage ? "No orders match this view." : "No orders awaiting assignment."}</Empty>}
    </Card>
    {!ordersPage && book?.positions.map((position) =>
      <PositionCard key={position.positionId} desk={desk} position={position} strategies={book.strategies}
        busy={busy} onAssign={(id) => void assign(id, position.positionId)}
        onStrategy={(strategyId) => void perform(async () => {
          const request: SavePositionStrategyRequest = { positionId: position.positionId, strategyId };
          await desk.api.post<TrackedPosition>(routes.POSITION_STRATEGY, request);
        })}
      />)}
    {book === null && !loadError && <Card><Empty>{ordersPage ? "Loading orders…" : "Loading positions…"}</Empty></Card>}
    {!ordersPage && book && !book.positions.length && <Card><Empty>Create a position to group related orders.</Empty></Card>}
  </div>;
}

function OrderDetails({ order }: { order: OrderSummary }) {
  return <details className="min-w-0">
    <summary className="cursor-pointer wrap-anywhere">
      {order.ticket.symbol} · {order.schwabStrategyType ?? title(order.strategyType ?? "order")} · {order.rawStatus ?? title(order.status ?? order.submissionState)}
      {order.brokerOrderId && ` · Schwab ${order.brokerOrderId}`}
    </summary>
    <div className="space-y-1 pt-1 text-xs text-secondary">
      <p>{order.enteredAt ? `${easternTime(order.enteredAt).date} ${easternTime(order.enteredAt).clock} ET` : UNKNOWN} · {order.orderId}</p>
      {order.ticket.legs.map((leg) => <p key={`${leg.symbol} ${leg.instruction}`}>
        {instructionName[leg.instruction]} {leg.quantity * order.ticket.quantity} {leg.symbol}
      </p>)}
      <p>Filled {order.filledQuantity ?? UNKNOWN} of {order.ticket.quantity} · Average {known(order.averageFillPrice, price)}</p>
      {order.statusMessage && <p>{order.statusMessage}</p>}
    </div>
  </details>;
}

function PositionCard({ desk, position, strategies, busy, onAssign, onStrategy }: {
  desk: Desk;
  position: TrackedPosition;
  strategies: Strategy[];
  busy: boolean;
  onAssign: (id: string) => void;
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
        window.location.hash = pageHref("builder");
      }
    };
    if (desk.legs.length > 0 || desk.ticket.kind !== "editing") desk.ask({ kind: "replaceTicket", apply });
    else apply();
  };
  const canDrop = (types: readonly string[]) => !busy && types.includes("text/griddle-order");
  const live = position.mode === "live" ? " live" : "";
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
    <CardHeader title={<span className="block max-w-48 truncate" title={position.name}>{position.name}</span>} note={position.symbol}>
      <Badge>{title(position.mode)}</Badge>
      <Badge>{title(position.state)}</Badge>
    </CardHeader>
    <div className="flex flex-wrap items-end gap-2 px-3 pb-2">
      <Field label="Strategy"><Select value={position.strategyId ?? ""} disabled={busy}
        onChange={(event) => onStrategy(event.target.value || null)}>
        <StrategyOptions strategies={strategies} />
      </Select></Field>
      <Button disabled={!desk.canStartPositionOrder} onClick={() => open(null)}>Add{live} order</Button>
      <Button disabled={!desk.canStartPositionOrder || picks.length < 1 || picks.length > 4}
        onClick={() => open("closing")}>Build{live} closing order</Button>
      <code className="wrap-anywhere text-xs text-muted">{position.positionId}</code>
    </div>
    {contracts.length > 0 && <div className="border-t border-line px-3 py-2">
      <p className="font-medium">Remaining contracts</p>
      {contracts.length > 4 && <p className="text-muted">Select up to four contracts to close per order.</p>}
      {contracts.map((leg) => <Checkbox key={leg.symbol} label={`${leg.quantity} ${leg.symbol}${leg.expired ? " · Expired" : ""}`}
        checked={chosen.includes(leg.symbol)} disabled={!leg.closingLeg || !leg.contract}
        onChange={(event) => setChosen(event.target.checked ? [...chosen, leg.symbol] : chosen.filter((symbol) => symbol !== leg.symbol))} />)}
    </div>}
    {position.contracts === null && <p className="px-3 pb-2 text-muted">Some executions are unresolved.</p>}
    {position.orders.map(({ role, order }) => <div key={order.orderId} className="flex items-start gap-2 border-t border-line px-3 py-2">
      <Badge>{title(role)}</Badge><OrderDetails order={order} />
    </div>)}
    {position.orders.length === 0 && <p className="border-t border-line px-3 py-2 text-muted">Add an order in the builder or drag an unassigned order here.</p>}
  </Card>;
}
