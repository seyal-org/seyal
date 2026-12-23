// The blocking <head> script that applies stored preferences before first paint (no flash).
// It is inline, so postbuild hashes it into the CSP. Keys and values are shared with src/lib/prefs.ts.

export const THEME_KEY = 'seyal.theme';
export const MOTION_KEY = 'seyal.motion';
/** Key written by the design mockups; read once as a fallback for the motion preference. */
export const LEGACY_MOTION_KEY = 'seyal.v7.motion';
export const THEME_COLORS = { dark: '#17181b', light: '#f1f1f4' } as const;

/**
 * Theme: stored 'light' or 'dark', default dark (the approved design is dark-first).
 * Motion: stored 'on' or 'off' wins in both directions; otherwise follow prefers-reduced-motion.
 * Storage access can throw (privacy modes); every read is guarded and failure keeps the defaults.
 */
export const PREFS_SCRIPT = `(function(){var d=document.documentElement,t='dark',m='on',v;try{v=localStorage.getItem('${THEME_KEY}');if(v==='light'||v==='dark')t=v;v=localStorage.getItem('${MOTION_KEY}')||localStorage.getItem('${LEGACY_MOTION_KEY}');if(v==='on'||v==='off')m=v;else if(matchMedia('(prefers-reduced-motion: reduce)').matches)m='off'}catch(e){}d.dataset.theme=t;d.dataset.motion=m;var c=document.querySelector('meta[name=theme-color]');if(c)c.setAttribute('content',t==='light'?'${THEME_COLORS.light}':'${THEME_COLORS.dark}')})()`;
