import "@fontsource-variable/geist";
import "./styles.css";

import { createRoot } from "react-dom/client";

import { forgetSession, HttpApi, signIn } from "./api";
import { App } from "./components/App";
import { SignedOut } from "./components/SignedOut";
import { Desk } from "./desk";
import { openHome } from "./pages";
import { restoreTheme } from "./theme";

const TICK_MS = 100;

restoreTheme(window.localStorage);

const root = createRoot(document.getElementById("root")!);
// Opening a new login link in this tab only changes the fragment.
window.addEventListener("hashchange", () => {
  if (window.location.hash.startsWith("#code=")) window.location.reload();
});

const session = await signIn(window.location, window.history, window.localStorage);
if (session === null) {
  root.render(<SignedOut />);
} else {
  openHome();
  let timer = 0;
  const api = new HttpApi(session, () => {
    window.clearInterval(timer);
    forgetSession(window.localStorage, session);
    root.render(<SignedOut />);
  });
  const desk = new Desk(api, window.localStorage);
  root.render(<App desk={desk} />);
  timer = window.setInterval(() => desk.tick(), TICK_MS);
}
