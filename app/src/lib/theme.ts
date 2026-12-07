// Appearance: System (follows macOS), Light or Dark. The choice is kept; System is the default.
// index.html applies the stored choice before the first paint; this module keeps it applied afterwards.
export type Theme = "light" | "dark";
export type Appearance = "system" | Theme;
const KEY = "cockpit.theme";
const system = (): Theme => (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
export const appearance = (): Appearance => {
  const stored = localStorage.getItem(KEY);
  return stored === "light" || stored === "dark" ? stored : "system";
};
const apply = () => {
  const choice = appearance();
  document.documentElement.dataset.theme = choice === "system" ? system() : choice;
};

export const currentTheme = (): Theme => (document.documentElement.dataset.theme as Theme | undefined) ?? system();
export function initTheme() {
  apply();
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", apply);
}
export function setAppearance(choice: Appearance) {
  if (choice === "system") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, choice);
  apply();
}
/** Palette: the other one, and it stays (it no longer falls back to following the system). */
export const toggleTheme = () => setAppearance(currentTheme() === "dark" ? "light" : "dark");
