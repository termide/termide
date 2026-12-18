- **The menu bar's menus can be hidden and reordered.** Bookmarks, Commands,
  Windows and AI are shown or hidden in **Settings → General → Menu bar**, and
  dragging a title along the bar moves it among the others, Options included
  (`Esc` during the drag puts it back); the order is saved when you let go.
  Both are `[menu] items = ["options", "windows", ...]` in `config.toml`: a
  menu left out is hidden, and without the key nothing changes. Options is
  never hidden, and Projects stays last, before the project buttons. A hidden
  menu still opens with its hotkey, and `Alt+M`/`F9` start on the first menu
  shown.
