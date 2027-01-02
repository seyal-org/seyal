# Menu bar: manual checks (macOS)

The model is unit-tested (`crates/seyal-term/src/menu_model.rs`). `scripts/test-macos-app.py` opens the bundled app on
the hosted macOS runner and checks what it can there (see [what macOS adds](#items-macos-adds)). The rest is done by
hand on a real window, with a throwaway `SEYAL_STATE_DIR` and `HOME` if you do not want to touch your own state.

1. Menu bar reads Seyal, File, Edit, View, Notifications, History, Window, Help. Seyal holds About, Settings…,
   Keep Mac Awake, Services, Hide, Hide Others, Show All, Quit. Seyal's own items show their shortcut as text after the name and give macOS none to act on (Hide, Hide Others and
   Minimize show none), so pressing Cmd+H or Cmd+M does not hide or minimise (it runs your own binding, or Seyal's: focus the pane to the left for Cmd+H, the master-stack layout for Cmd+M). macOS may add its own items with the
   system's shortcuts: Enter Full Screen in View, Start Dictation and Emoji & Symbols in Edit (look at Edit and View
   after a couple of seconds and after opening them); those are the system's, and Show Tab Bar / Show All Tabs must
   not appear. macOS's Start Dictation and Emoji & Symbols are not Seyal items: check whether they do anything useful
   with Seyal's text input (unverified; note the result). Also check that Enter Full Screen and ⌃⌘F both toggle full
   screen once, never twice.
2. Seyal > Settings… and the palette's Settings… entry open the Settings sheet.
3. File: New Workspace and New Tab create them; Split Pane Right/Down split; Command Palette… opens the palette;
   Go to Workspace… opens it filtered to workspaces. Close Pane, Tab, Other Tabs and Workspace follow their
   [confirmation rules](term-keys.md). Close Window follows the red button’s `quit.behavior` rule.
   With `ask` and an empty running list, it leaves the background service running without prompting.
4. Edit: select text, Edit > Copy, then Paste into the pane. With no pane focused both are grey. Find… opens find.
5. View: Toggle Sidebar, Show Changed Files, Show Folder, Background Activity, tab and pane navigation, Bigger/Smaller/
   Actual Text Size. Enter Full Screen in View is macOS's own item (there is no Seyal item for it: the full-screen
   command stays on its key and in the palette); it works and shows ⌃⌘F.
6. Notifications: items grey out with nothing to show; Show Notifications opens the centre; Mark All as Read and
   Clear All Notices follow the counts.
7. History > Reopen Closed Pane after closing an idle pane.
8. Window: Minimize, Zoom, Bring All to Front, window list. Help: three links open in the default browser.
9. Menu-bar icon (Settings > General > Menu bar > Show Seyal in the menu bar, on by default): the icon appears with a glyph that
   reads in light and dark menu bars. Start an agent that needs you: a number appears beside the icon and the menu
   header says "1 needs you". Minimize the window, choose the agent in the icon's menu: the window returns on that
   pane. Open Seyal raises the window. Turn the setting off: the icon disappears at once.
10. Keep Mac Awake: choose it in the Seyal menu or the icon (checkmark appears in both). In a terminal run
    `pmset -g assertions | grep -i caffeinate`: a `caffeinate` assertion (PreventUserIdleSystemSleep) is listed. Choose
    it again: the line is gone. Toggle with `seyalctl power.keep_awake '{"on":true}'`: both checkmarks follow.
    Quit Seyal's service: no assertion remains.
11. Open Seyal and agent clicks: minimise the window, then choose Open Seyal in the icon's menu: the window comes back in
    front. Choose Seyal > Hide Seyal, then the icon's Open Seyal: the app unhides and comes forward. Do the same after
    switching to another app.
12. The icon queues nothing: hover and click the icon a few hundred times, then check the process memory stays flat
    (Seyal registers a no-op icon-event handler at start-up so the library's own event queue is never used).
13. Quit Seyal from the menu or the icon ends the window's process; the service keeps running (as Dock > Quit).

## Items macOS adds

What Seyal does with each item macOS puts in its menus, and why (#373). The first inventory was taken on
macOS 27.2.1 (26B131). The shortcuts below are from that run: the hosted macOS 26 runner lists Enter Full Screen,
Start Dictation and Emoji & Symbols as Globe chords (Globe with F, D and E) instead.

| Item | Menu | Shortcut | Decision | Reason |
| --- | --- | --- | --- | --- |
| Enter Full Screen | View | ⌃⌘F | Keep | The standard window command. Seyal's own ⌃⌘F does the same, so nothing is lost when the menu takes the chord. |
| Emoji & Symbols | Edit | ⌃⌘Space | Keep | The system's way to enter text that a keyboard has no key for. No Seyal command uses the chord. |
| Start Dictation | Edit | none recorded | Keep | A system input method. Taking it away would hide it from people who depend on it. |
| Writing Tools | Edit | none recorded | Keep | macOS decides when its commands are available. Seyal adds no handler for them. |
| AutoFill | Edit | none recorded | Keep | macOS decides when it applies. Contact, Passwords and Credit Card were all greyed out with a terminal focused. |
| Show Tab Bar, Show All Tabs | View, Window | none | Remove | Seyal has its own tabs (`disable_system_additions` in `macos_menu.rs`). |

A person who binds ⌃⌘F or ⌃⌘Space to something else does not get it, because macOS takes the chord first
([keyboard bindings](term-keys.md)). The Globe key's chords belong to macOS and never reach a terminal.

`scripts/test-macos-app.py` fails when a menu item other than the first two in the table carries a shortcut without the
Globe key, when Ctrl with a letter does not reach the program in the terminal exactly once, when ⌘H or ⌘M hides or
minimises the window, and when ⌃⌘F toggles full screen twice. A new item in a later macOS therefore needs a decision here first.

Still checked by hand, with a terminal focused and `cat` running in it:

1. Edit > Emoji & Symbols, choose an emoji: it appears once in the terminal.
2. Edit > Start Dictation, say a few words: they appear once in the terminal. This asks for the microphone.
3. Edit > Writing Tools: note which entries are enabled, choose one, and check that the terminal's text and input do
   not change.
