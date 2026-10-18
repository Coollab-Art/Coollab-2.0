The [[Editor]] describes its UI to screen readers through egui's AccessKit tree, built only while a screen reader (or `window.ui_tree` / `window.click`, which read the same tree) is attached. What is still missing from it:

- `egui_dock` tab headers are not in the tree (no `WidgetInfo`), so tabs cannot be read or clicked. Fix upstream in `egui_dock`, or describe them ourselves?
- The node canvas - see [[egui-noodle]].
- The preview is an image with no description at all. A label saying what it shows, or the compile error, which is otherwise only drawn over it (the toasts and the Errors window are in the tree)?
- Bounds of widgets inside the node canvas come out in graph space, not on screen: egui reports AccessKit bounds in the transformed layer's own space. A screen reader's highlight and `window.ui_tree`'s `bounds` are both wrong there (clicking through AccessKit still works). Transform them in egui upstream, or fix them up in the tree we hand out?
- Not yet tried with a real screen reader (Narrator, NVDA, VoiceOver): what the tree reads like in practice is unknown.
