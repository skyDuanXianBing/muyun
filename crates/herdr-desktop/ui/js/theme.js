// 外观：跟随系统、浅色、深色，以及字号。
import { send } from './bridge/index.js';
import { repaint } from './content/diagram.js';
import { store } from './store.js';

const dark = matchMedia('(prefers-color-scheme: dark)');
export const CHOICES = [['auto', '跟随系统'], ['light', '浅色'], ['dark', '深色']];
export const currentTheme = () => (CHOICES.some(([k]) => k === store.prefs.theme) ? store.prefs.theme : 'auto');

export function applyTheme() {
  const theme = currentTheme();
  const effective = theme === 'auto' ? (dark.matches ? 'dark' : 'light') : theme;
  const root = document.documentElement;
  if (root.dataset.theme !== effective) { root.dataset.theme = effective; repaint(); }
  send('theme.set', { theme, effective });
}

export const SIZES = [['small', '小'], ['normal', '标准'], ['large', '大'], ['huge', '特大']];
export const currentSize = () => (SIZES.some(([k]) => k === store.prefs.textSize) ? store.prefs.textSize : 'normal');
export function applySize() { document.documentElement.dataset.size = currentSize(); }

export function setTheme(theme) { store.setPref({ theme }); applyTheme(); }
dark.addEventListener('change', () => { if (currentTheme() === 'auto') applyTheme(); });
