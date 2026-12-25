export function SignedOut() {
  return (
    <main className="signed-out">
      <h1>Griddle</h1>
      <p>This page has no session with the local host.</p>
      <p>
        Run <code>.\run.cmd</code> or <code>griddle open</code> again.
      </p>
    </main>
  );
}
