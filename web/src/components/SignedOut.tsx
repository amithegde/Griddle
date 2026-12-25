export function SignedOut() {
  return (
    <main className="flex h-full flex-col items-center justify-center gap-2">
      <h1 className="text-xl font-semibold">Griddle</h1>
      <p>This page has no session with the local host.</p>
      <p>
        Run <code>.\run.cmd</code> or <code>griddle open</code> again.
      </p>
    </main>
  );
}
