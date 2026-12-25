import { useState } from "react";

import type { Confirmation, Desk } from "../desk";

function heading(confirmation: Confirmation): string {
  switch (confirmation.kind) {
    case "symbol":
      return `Discard the legs and load ${confirmation.symbol}?`;
    case "cancel":
      return `Cancel order ${confirmation.orderId}?`;
    case "group":
      return "Group selected positions";
    case "rename":
      return "Rename strategy group";
    case "ungroup":
      return "Ungroup these positions?";
    case "legQuantity":
      return "Leg quantity";
    case "reconciled":
      return "Have you verified the order status in Open orders or Order history?";
    case "load":
      return "Replace the current builder legs?";
  }
}

export function Dialog({ desk }: { desk: Desk }) {
  const confirmation = desk.confirmation!;
  const prompt = ["group", "rename", "legQuantity"].includes(confirmation.kind);
  const [input, setInput] = useState(() => {
    if (confirmation.kind === "rename") {
      return desk.groups?.find((group) => group.groupId === confirmation.groupId)?.name ?? "";
    }
    if (confirmation.kind === "legQuantity") {
      return String(desk.legs[confirmation.index]?.order.quantity ?? "");
    }
    return "";
  });
  return (
    <div className="backdrop">
      <form
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-label={heading(confirmation)}
        onSubmit={(event) => {
          event.preventDefault();
          desk.confirm(input);
        }}
      >
        <p>{heading(confirmation)}</p>
        {prompt && (
          <input
            className="input"
            aria-label={heading(confirmation)}
            autoComplete="off"
            autoFocus
            value={input}
            onChange={(event) => setInput(event.target.value)}
          />
        )}
        <div className="actions end">
          <button
            type="button"
            className="button"
            autoFocus={!prompt}
            onClick={() => desk.dismissConfirmation()}
          >
            Back
          </button>
          <button className="button primary">Confirm</button>
        </div>
      </form>
    </div>
  );
}
