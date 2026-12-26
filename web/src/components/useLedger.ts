import { useCallback, useEffect, useState } from "react";

import { HostError } from "../api";
import {
  routes,
  type AssignOrderRequest,
  type OrderHistoryResponse,
  type OrderRole,
  type OrderSummary,
  type PositionOrder,
  type Strategy,
  type TrackedPosition,
} from "../api.gen";
import type { Desk } from "../desk";

const READ_MS = 5_000;

export const errorText = (error: unknown): string =>
  error instanceof HostError ? error.message : "The local host did not respond.";

export interface Book {
  positions: TrackedPosition[];
  strategies: Strategy[];
  orders: OrderSummary[];
  /** What the positions know of their orders, by order. */
  details: ReadonlyMap<string, PositionOrder>;
}

/** The positions, their orders and the strategies, read again while the page is open. */
export function useLedger(desk: Desk) {
  const [loaded, setLoaded] = useState<{ book: Book; revision: number } | null>(null);
  const [loadError, setLoadError] = useState("");
  const [actionError, setActionError] = useState("");
  const [notice, setNotice] = useState("");
  const [revision, reload] = useState(0);
  const [busy, setBusy] = useState(false);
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
        if (!active) return;
        const details = new Map(
          positions.flatMap((position) =>
            position.orders.map((entry) => [entry.order.orderId, entry] as const),
          ),
        );
        setLoaded({ book: { positions, strategies, orders: history.orders, details }, revision });
        setLoadError("");
      } catch (error) {
        if (active) setLoadError(errorText(error));
      } finally {
        reading = false;
      }
    };
    void read();
    const timer = window.setInterval(() => void read(), READ_MS);
    return () => { active = false; window.clearInterval(timer); };
  }, [desk, revision]);

  const refresh = useCallback(() => reload((old) => old + 1), []);
  /** Runs one change at a time, then reads everything again. Says whether it was done. */
  const perform = async (action: () => Promise<void>): Promise<boolean> => {
    if (busy) return false;
    setBusy(true);
    setActionError("");
    setNotice("");
    try {
      await action();
      refresh();
      return true;
    } catch (error) {
      setActionError(errorText(error));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const assign = (orderId: string, positionId: string, role: OrderRole | null) =>
    perform(async () => {
      const request: AssignOrderRequest = { orderId, positionId, role };
      await desk.api.post<TrackedPosition>(routes.ASSIGN_ORDER, request);
      setNotice("Order assigned.");
    });
  const cancel = (order: OrderSummary) =>
    desk.ask({ kind: "cancel", orderId: order.orderId, order, refresh });
  return {
    book: loaded?.book ?? null,
    updating: loaded?.revision !== revision && !loadError,
    loadError, actionError, notice, setNotice, busy, refresh, perform, assign, cancel,
  };
}

export type Ledger = ReturnType<typeof useLedger>;
