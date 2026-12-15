# Terminal window dispatch

The window uses bounded workers for input, tab creation, viewport updates, and palette actions. Session input is submitted in order with its target attached. Paste confirmation and tab creation hold subsequent keyboard input until the window can apply the result. Input waiting for a new tab is discarded if creation fails or a newer focus choice supersedes it.

Render and mouse-mode decisions use cached state. Event-driven layout and activity refreshes, health polling, and directory reads run off the event loop. Directory and resize replies apply only to their current target. New Tab reads the resulting layout on its worker before returning focus to the window.

Palette actions keep the window's service connection when they could depend on connection-scoped state. Only known independent operations use a worker connection. A pending authentication or restriction request gates new work until the reply arrives. A restricted connection that is lost requires reopening the window, since reconnecting would discard the restriction. Requests with an uncertain outcome are never replayed.
