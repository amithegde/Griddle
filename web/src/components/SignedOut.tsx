export function SignedOut() {
  return (
    <main className="flex h-full flex-col items-center justify-center gap-2">
      <h1 className="text-xl font-semibold">Griddle</h1>
      <p>This page has no session with the local host.</p>
      {import.meta.env.DEV ? (
        <p>Get a login link with <code>griddle open --print-url</code> and change its port to 5173 before opening it.</p>
      ) : (
        <p>Run <code>.\run.cmd</code> or <code>griddle open</code> again.</p>
      )}
    </main>
  );
}
