// The theme that was chosen last, before the page is first painted. A file and not an inline script, as the
// page takes scripts only from its own address. Each canvas has a copy in its `public/`: see `src/theme.ts`.
try {
  const theme = localStorage.getItem('canvas:theme') ?? localStorage.getItem('doc-canvas:theme');
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
} catch {
  // Storage may be blocked: the page follows the system.
}
