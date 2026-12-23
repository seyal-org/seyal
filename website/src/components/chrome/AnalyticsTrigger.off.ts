// Stands in for AnalyticsTrigger.tsx when ANALYTICS_PROVIDER is unset (see next.config.ts): a plain server
// module with no client code, so the default build carries no analytics code at all. The layout renders the
// trigger only when a provider is configured, so this is never called.
export const AnalyticsTrigger = (): null => null;
