export type ThemeMode = 'dark' | 'light' | 'system';

const KEY = 'dirlite.theme';
const media = window.matchMedia('(prefers-color-scheme: dark)');

export function getThemeMode(): ThemeMode {
  const stored = localStorage.getItem(KEY);
  return stored === 'light' || stored === 'system' ? stored : 'dark';
}

function apply(mode: ThemeMode): void {
  const dark = mode === 'dark' || (mode === 'system' && media.matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
}

export function setThemeMode(mode: ThemeMode): void {
  localStorage.setItem(KEY, mode);
  apply(mode);
}

export function nextThemeMode(mode: ThemeMode): ThemeMode {
  return mode === 'dark' ? 'light' : mode === 'light' ? 'system' : 'dark';
}

/** Call once before mounting, so the first paint already uses the right theme. */
export function initTheme(): void {
  apply(getThemeMode());
  media.addEventListener('change', () => apply(getThemeMode()));
}
