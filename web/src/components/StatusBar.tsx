import type { Desk } from "../desk";
import { time } from "../format";

export function StatusBar({ desk }: { desk: Desk }) {
  const connected = desk.health !== null;
  return (
    <footer className="status">
      <span className={connected ? "pos" : "neg"}>● {connected ? "Connected" : "Offline"}</span>
      {connected && (
        <span className="muted">
          Quotes{" "}
          {time(desk.underlying?.quoteAt ?? desk.health?.stream.lastQuoteAt, "clock")}
        </span>
      )}
      {desk.health?.auth.state === "authorizationRequired" && (
        <span className="warn">Broker authorization required</span>
      )}
      {desk.connectionError && <span className="muted">{desk.connectionError}</span>}
      <span className="spacer" />
      {!connected && (
        <button className="button small" onClick={() => desk.poll()}>
          Reconnect
        </button>
      )}
    </footer>
  );
}
