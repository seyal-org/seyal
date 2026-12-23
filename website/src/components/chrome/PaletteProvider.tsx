'use client';

import {
  Component,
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
// React caches a rejected lazy import, so a retry after a failed load needs a fresh lazy component.
let Palette = lazy(loadPalette);
const resetPalette = () => {
  Palette = lazy(loadPalette);
};

/** Turns a failed chunk load into a callback instead of a blank page. */
class LoadBoundary extends Component<{ onError: () => void; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  override componentDidCatch() {
    this.props.onError();
  }
  override render() {
    return this.state.failed ? null : this.props.children;
  }
}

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
 * Owns palette state and shortcuts: Cmd+Shift+P or Ctrl+Shift+P (the app's palette key) toggles anywhere, '/' opens outside text fields.
 * While open the page (`#site-root`) is inert so focus and screen readers stay in the dialog, and focus
 * returns to the opener on close.
 */
export function PaletteProvider({ children }: { children: ReactNode }) {
  const [isOpen, setOpen] = useState(false);
  const [failed, setFailed] = useState(false);
  const opener = useRef<HTMLElement | null>(null);

  const open = useCallback(() => {
    opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setOpen(true);
  }, []);
  const close = useCallback(() => setOpen(false), []);
  const onLoadError = useCallback(() => {
    resetPalette();
    setOpen(false);
    setFailed(true);
  }, []);
  const prefetch = useCallback(() => void loadPalette(), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      if (e.key === 'Escape' && isOpen) {
        // Also covers the moment the chunk is still loading and the dialog cannot handle keys yet.
        e.preventDefault();
        close();
      } else if ((e.metaKey || e.ctrlKey) && !e.altKey && e.shiftKey && e.key.toLowerCase() === 'p') {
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
    // Scroll lock through an attribute and a stylesheet rule: the CSP forbids style attributes in markup.
    document.documentElement.dataset.paletteOpen = '';
    return () => {
      root?.removeAttribute('inert');
      delete document.documentElement.dataset.paletteOpen;
      const target = opener.current;
      if (target?.isConnected) target.focus();
    };
  }, [isOpen]);

  // Interactive from here on: handlers are attached. Tests and scripts wait for this marker.
  useEffect(() => {
    document.documentElement.dataset.ready = '';
  }, []);

  const api = useMemo<PaletteApi>(() => ({ open, prefetch }), [open, prefetch]);
  return (
    <PaletteContext.Provider value={api}>
      <div id="site-root">{children}</div>
      {isOpen && (
        <LoadBoundary onError={onLoadError}>
          <Suspense fallback={null}>
            <Palette onClose={close} />
          </Suspense>
        </LoadBoundary>
      )}
      {failed && (
        <div className="notice" role="alert">
          Search could not load. Check your connection and try again.
          <button type="button" onClick={() => setFailed(false)}>
            Dismiss
          </button>
        </div>
      )}
    </PaletteContext.Provider>
  );
}
