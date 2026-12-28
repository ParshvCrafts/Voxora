// Voxora's windows are web pages, but must not act like browser tabs: no reload that throws away
// what is on screen, no print dialog, no browser menu. Text fields keep their menu (copy, paste).
const BROWSER_KEYS = ["r", "p", "f", "g", "j", "u", "s", "o", "+", "-", "=", "0"];

window.addEventListener("keydown", (e) => {
  const chord = (e.ctrlKey || e.metaKey) && !e.altKey && BROWSER_KEYS.includes(e.key.toLowerCase());
  const history = e.altKey && !e.ctrlKey && (e.key === "ArrowLeft" || e.key === "ArrowRight");
  if (chord || history || ["F3", "F5", "F7"].includes(e.key)) e.preventDefault();
});
window.addEventListener("contextmenu", (e) => {
  if (!(e.target as Element).closest("input, textarea") && !window.getSelection()?.toString()) e.preventDefault();
});
