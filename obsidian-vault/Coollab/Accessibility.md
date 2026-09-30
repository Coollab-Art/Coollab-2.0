The [[Editor]] describes its UI to screen readers through egui's AccessKit tree, built only while a screen reader (or `window.ui_tree` / `window.click`, which read the same tree) is attached. What is still missing from it:

- `egui_dock` tab headers are not in the tree (no `WidgetInfo`), so tabs cannot be read or clicked. Fix upstream in `egui_dock`, or describe them ourselves?
- The node canvas - see [[egui-noodle]].
- The preview is an image with no description at all. A label saying what it shows, or the last error, which is otherwise only drawn over it?
- Not yet tried with a real screen reader (Narrator, NVDA, VoiceOver): what the tree reads like in practice is unknown.
