'use client';

import {
  Suspense,
  createContext,
  lazy,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';

// The dialog and its sources load on first open (or on pointer/focus of the trigger), not with the page.
const loadPalette = () => import('./Palette');
const Palette = lazy(loadPalette);

type PaletteApi = { readonly open: () => void; readonly prefetch: () => void };
const PaletteContext = createContext<PaletteApi | null>(null);

export function usePalette(): PaletteApi {
  const value = useContext(PaletteContext);
  if (!value) throw new Error('usePalette must be used inside <PaletteProvider>');
  return value;
}

/** True when the key event comes from a place where typing '/' must stay typing. */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName);
}

/**
 * Owns palette state and shortcuts: Cmd+K or Ctrl+K toggles anywhere, '/' opens outside text fields.
 * While open the page (`#site-root`) is inert so focus and screen readers stay in the dialog, and focus
 * returns to the opener on close.
 */
export function PaletteProvider({ children }: { children: ReactNode }) {
  const [isOpen, setOpen] = useState(false);
  const opener = useRef<HTMLElement | null>(null);

  const open = useCallback(() => {
    opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setOpen(true);
  }, []);
  const close = useCallback(() => setOpen(false), []);
  const prefetch = useCallback(() => void loadPalette(), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (isOpen) close();
        else open();
      } else if (e.key === '/' && !e.metaKey && !e.ctrlKey && !e.altKey && !isOpen && !isTypingTarget(e.target)) {
        e.preventDefault();
        open();
      }
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  }, [isOpen, open, close]);

  useEffect(() => {
    if (!isOpen) return;
    const root = document.getElementById('site-root');
    root?.setAttribute('inert', '');
    return () => {
      root?.removeAttribute('inert');
      const target = opener.current;
      if (target?.isConnected) target.focus();
    };
  }, [isOpen]);

  const api = useMemo<PaletteApi>(() => ({ open, prefetch }), [open, prefetch]);
  return (
    <PaletteContext.Provider value={api}>
      <div id="site-root">{children}</div>
      {isOpen && (
        <Suspense fallback={null}>
          <Palette onClose={close} />
        </Suspense>
      )}
    </PaletteContext.Provider>
  );
}
