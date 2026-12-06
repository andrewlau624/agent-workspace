// Light or dark: the system's choice until the user picks one (palette → "Switch theme").
export type Theme = "light" | "dark";
const KEY = "cockpit.theme";
const system = (): Theme => (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
const apply = () => {
  document.documentElement.dataset.theme = (localStorage.getItem(KEY) as Theme | null) ?? system();
};

export const currentTheme = (): Theme => (document.documentElement.dataset.theme as Theme | undefined) ?? system();
export function initTheme() {
  apply();
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", apply);
}
export function toggleTheme() {
  const next: Theme = currentTheme() === "dark" ? "light" : "dark";
  if (next === system()) localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, next);
  apply();
}
