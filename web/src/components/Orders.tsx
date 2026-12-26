import { useState } from "react";

import { routes, type ImportOrdersRequest, type ImportOrdersResponse, type OrderSummary, type TradeMode } from "../api.gen";
import type { Desk } from "../desk";
import { easternTime } from "../format";
import { canAssign, workingOrder } from "../orders";
import { pageHref, positionHref } from "../pages";
import { Button, ButtonLink } from "../ui/Button";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Field, Input } from "../ui/Field";
import { Segmented } from "../ui/Segmented";
import { Tabs } from "../ui/Tabs";
import { AssignForm, CancelAction, LedgerMessages } from "./LedgerParts";
import { OrderRow } from "./OrderRow";
import { useLedger, type Ledger } from "./useLedger";

type Filter = "all" | "working" | "filled" | "unassigned";

const FILTERS: Record<Filter, (order: OrderSummary) => boolean> = {
  all: () => true,
  working: workingOrder,
  filled: (order) => order.status === "filled",
  unassigned: canAssign,
};

export function Orders({ desk }: { desk: Desk }) {
  const ledger = useLedger(desk);
  const { book } = ledger;
  const [filter, setFilter] = useState<Filter>("all");
  const [mode, setMode] = useState<"all" | TradeMode>("all");
  const [symbol, setSymbol] = useState("");
  const [importing, setImporting] = useState(false);
  const matches = book?.orders.filter((order) =>
    (mode === "all" || order.tradeMode === mode) &&
    order.ticket.symbol.toUpperCase().includes(symbol.trim().toUpperCase())) ?? [];
  const shown = matches.filter(FILTERS[filter]);
  const working = shown.filter(workingOrder);
  const done = shown.filter((order) => !workingOrder(order));
  const count = (each: Filter) => (book ? matches.filter(FILTERS[each]).length : undefined);
  const list = (orders: OrderSummary[]) => orders.map((order) =>
    <Order key={order.orderId} desk={desk} ledger={ledger} order={order} />);
  return <>
    <LedgerMessages ledger={ledger} />
    <Card aria-busy={ledger.updating}>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 pr-2">
        <Tabs label="Show orders" value={filter} onChange={setFilter} tabs={[
          { value: "all", name: "All orders", note: count("all") },
          { value: "working", name: "Working", note: count("working") },
          { value: "filled", name: "Filled", note: count("filled") },
          { value: "unassigned", name: "Unassigned", note: count("unassigned") },
        ]} />
        <span className="flex-1" />
        <Input className="max-w-36" type="search" placeholder="Symbol" aria-label="Filter orders by symbol"
          value={symbol} onChange={(event) => setSymbol(event.target.value)} />
        <Segmented label="Trade mode" value={mode} onChange={setMode} options={[
          { value: "all", name: "All" }, { value: "live", name: "Live" }, { value: "paper", name: "Paper" },
        ]} />
        <Button aria-expanded={importing} onClick={() => setImporting(!importing)}>Import orders</Button>
        <ButtonLink variant="primary" icon="plus" href={pageHref("builder")}>New trade</ButtonLink>
      </div>
      {importing && <ImportForm desk={desk} ledger={ledger} close={() => setImporting(false)} />}
    </Card>
    {working.length > 0 && <Card label="Working orders">
      <CardHeader title="Working orders" note={working.length} />
      {list(working)}
    </Card>}
    {book && (done.length > 0 || working.length === 0) && <Card label="Order history">
      <CardHeader title="Order history" note={done.length}>
        <Button variant="soft" onClick={ledger.refresh}>Refresh</Button>
      </CardHeader>
      {done.length ? list(done) : <Empty>{book.orders.length
        ? "No orders match this view." : "Orders appear here once you submit one or import them from Schwab."}</Empty>}
    </Card>}
    {book === null && !ledger.loadError && <Card><Empty>Loading orders…</Empty></Card>}
  </>;
}

function Order({ desk, ledger, order }: { desk: Desk; ledger: Ledger; order: OrderSummary }) {
  const [assigning, setAssigning] = useState(false);
  const { book, busy } = ledger;
  const position = book?.positions.find((each) => each.positionId === order.positionId);
  return <>
    <OrderRow order={order} detail={book?.details.get(order.orderId)} role={order.orderRole} now={desk.now()}
      context={position && <a className="text-accent hover:underline"
        href={positionHref(position.positionId)}>{position.name}</a>}
      actions={<>
        <CancelAction desk={desk} order={order} cancel={ledger.cancel} />
        {canAssign(order) && <Button aria-expanded={assigning} onClick={() => setAssigning(!assigning)}>Assign…</Button>}
      </>} />
    {assigning && canAssign(order) && <AssignForm order={order} positions={book?.positions ?? []} busy={busy}
      assign={(positionId, role) => void ledger.assign(order.orderId, positionId, role).then((done) => { if (done) setAssigning(false); })} />}
  </>;
}

function ImportForm({ desk, ledger, close }: { desk: Desk; ledger: Ledger; close: () => void }) {
  const today = easternTime(desk.now()).date;
  const [from, setFrom] = useState(today);
  const [to, setTo] = useState("");
  return <form aria-label="Import Schwab orders" className="flex flex-wrap items-end gap-2 border-t border-line p-3" onSubmit={(event) => {
    event.preventDefault();
    void ledger.perform(async () => {
      const request: ImportOrdersRequest = { from, to: to || null };
      const imported = await desk.api.post<ImportOrdersResponse>(routes.IMPORT_ORDERS, request);
      ledger.setNotice(`${imported.orders.length} orders synced.${imported.skipped ? ` ${imported.skipped} skipped.` : ""}${imported.truncated ? " Narrow the date range for remaining orders." : ""}`);
      close();
    });
  }}>
    <Field label="From (ET)"><Input type="date" required max={to || today} value={from} onChange={(event) => setFrom(event.target.value)} /></Field>
    <Field label="Through (ET), or blank for today"><Input type="date" min={from} max={today} value={to} onChange={(event) => setTo(event.target.value)} /></Field>
    <Button type="submit" disabled={ledger.busy || !desk.token?.connected}>Import from Schwab</Button>
    <Button type="button" variant="soft" onClick={close}>Back</Button>
    {!desk.token?.connected && <span className="text-sm text-muted">Connect to Schwab to import orders.</span>}
  </form>;
}
