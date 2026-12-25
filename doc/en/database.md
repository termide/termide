# Database Viewer

Termide includes a built-in database browser for **SQLite**, **PostgreSQL** and
**MySQL/MariaDB**. It connects over the native wire protocol (no external client
tools required), lists a database's tables, and shows rows in a scrollable grid
with sorting and per-column filtering.

Browsing issues only `SELECT` and catalog queries. Values can be edited (see
[Editing values](#editing-values)); until you do, nothing is written — a SQLite
file is even held open read-only and reopened for writing on the first edit.

## Opening a connection

Connections are ordinary **bookmarks** whose path is a database URL. Add a
bookmark (Bookmarks menu → Add) and put the connection URL in the *Path* field:

| Engine | URL example |
|--------|-------------|
| SQLite | `sqlite:///absolute/path/to/app.db` |
| PostgreSQL | `postgres://user@host:5432/mydb` |
| MySQL / MariaDB | `mysql://user@host:3306/mydb` |

Activating a database bookmark opens the Database panel and connects in the
background — the UI never blocks while connecting.

There are two more ways to open a database without a bookmark:

- **Open a local SQLite file directly.** Press `Enter` or `F3` on a `.db` /
  `.sqlite` / `.sqlite3` / `.db3` file in the file manager — it opens in the
  database viewer instead of the hex viewer.
- **Windows ▸ Open…** (or `Ctrl+G`) accepts a connection URL
  (`sqlite://` / `postgres://` / `mysql://`) as well as a file path, a
  directory, or an `http(s)://` address, and routes it to the matching viewer.

### Passwords

Leave the password out of the URL. When the server refuses the login, the
panel takes the password from the [password vault](passwords.md) or asks
for it, with a checkbox to keep it in the vault. The password never becomes
part of the panel's URL, so the saved layout does not contain it.

Password-less authentication (PostgreSQL `~/.pgpass`/peer/trust, a Unix
socket, `PGPASSWORD`, …) keeps working as before. A password written into
the URL (`postgres://user:secret@host/db`) is still used, but it is not
saved with the layout: when the panel is restored, it takes the password
from the vault or asks for it, as above. When you save such a URL as a
bookmark, Termide offers to move the password into the vault.

The vault keeps a password for the server, port and user in the URL's
address, so a PostgreSQL URL may not name others in its query: one with
`?host=`, `?hostaddr=`, `?port=`, `?user=` or `?password=` is refused.
A Unix socket directory (`?host=/run/postgresql`) is still accepted.

## Layout

```
┌─ Database ──────────────────────────────────────────┐
│ Table ▾ users                                        │
│ id │ name  │ score │ active                          │
│  1 │ alice │ 1.5   │ true                             │
│  2 │ bob   │ 2.25  │ false                            │
│  3 │ carol │ NULL  │ true                             │
└──────────────────────────────────────────────────────┘
```

A **table selector** sits on top; the **data grid** fills the rest. When the
connection URL omits a database (PostgreSQL/MySQL), a **database selector**
appears to its left; the viewer auto-selects the first database so data shows
immediately, and you can switch to another via that selector. The grid
has a 2D cell cursor: the highlighted cell is the target for sorting, filtering
and copying. A **vertical scrollbar** on the right shows how far through the
whole table you are (across pages), and a **horizontal scrollbar** along the
bottom appears when the columns are wider than the panel. The shared status bar
shows the current range, total row count, active sort and filter, e.g.
`app.db · users · rows 1–200 of 1203 · sort: name ↑ · filter: 1`, followed by
`✓ Saved` after an edit until the next key.

## Keys

| Key | Action |
|-----|--------|
| `Tab` | Switch focus between the table selector and the grid |
| `Enter` / `Space` (on selector) | Open the table dropdown |
| `↑ ↓ ← →` | Move the cell cursor (auto-scrolls rows and columns) |
| `PageUp` / `PageDown` | Move a screenful; loads the next/previous window at the edges |
| `Home` / `End` | Jump to the first / last row |
| `S` | Sort by the current column — cycles ascending → descending → unsorted |
| `Ctrl+F` / `F3` | Filter the current column (opens the filter dialog) |
| `Shift+F3` | Clear all filters |
| `Enter` (on grid) | Edit the current cell in place, its value selected (`Enter` saves, `Escape` discards) |
| `Space` / `F12` (on grid) | Open the row dialog: edit any value, or copy the row |
| `Ctrl+C` | Copy the current cell value |
| `Ctrl+Y` | Copy the current row as tab-separated values |
| `Ctrl+R` | Refresh the table list and reload the current view |

These action keys are configurable under `[database.keybindings]` in the config
and appear in the help window (`F1`). Navigation keys (Tab, arrows, PageUp/Down,
Home/End) are fixed.

**Mouse:** click the table selector to open it, click a column header to cycle
its sort, and click a data cell to move the cursor there. The wheel moves the
cursor three rows a notch, paging the window as the arrows do, `Shift`+wheel
moves it across columns, and over an open selector list the wheel moves the
list's cursor.

## Sorting

Press `s` on a column to sort by it server-side. The cycle is
**ascending → descending → unsorted**; "unsorted" issues no `ORDER BY`, which is
the cheapest option on large tables. The sorted column shows a `↑`/`↓` arrow in
its header. One column at a time.

> On PostgreSQL, whose natural order is not stable across pages (an edited row
> moves), rows are also ordered by the table's primary key — alone when the
> table is unsorted, after the chosen column otherwise. A table without a
> primary key keeps the server's order; apply a sort if you need a stable one.

## Filtering

`Ctrl+F` (or `F3`) opens the filter dialog in the value of the current column,
so a filter on it is typed at once. The dialog lists **every column** — one
row each with the column name, an **operator selectbox** and a value. Within a
row, ←/→ switch focus between the operator and the value, and ↑/↓ move between
rows; press Enter on the operator to open its dropdown (the first option means
"no condition"). The available operators depend on the column's type:

- **Text:** contains, starts with, ends with, =, ≠, is null, is not null
- **Numeric / date:** =, ≠, >, ≥, <, ≤, is null, is not null
- **Boolean:** =, ≠, is null, is not null

Typing a value auto-selects a default operator if the column was still `—`, so
you can just type. Bottom buttons: **Apply**, **Clear filters**, **Cancel**.
Applying replaces the whole filter set, and each filtered column shows a `▽`
in its header (after the sort arrow, if any); conditions on different columns combine
with **AND**; an operator left without a value is ignored. `contains`/`starts
with`/`ends with` are case-insensitive. `Shift+F3` clears all filters without
opening the dialog. Values are always sent as bound parameters; if a filter
produces a database error (e.g. a non-numeric value on a numeric column) it is
shown as a non-fatal warning in the status bar and the current data stays.

## Row detail and editing

Press `Space` on a row to open the row dialog: every column on its own line,
with the value in full — useful for long text, JSON or wide rows that don't fit
the grid. Values are editable there, and the dialog can also copy the row as
**TSV**, **JSON**, or an **INSERT** statement. It opens on the field of the
current column, or on the first editable field when that column is part of the
primary key.

Move between fields with `Tab` / arrow keys, type to change a value, and press
`Enter` to jump to the button bar — then `Save` writes every changed column.
A column that accepts NULL shows a `[ ] NULL` checkbox toggled with `Space`;
clearing the text field writes an empty value, not NULL. Primary-key columns are
shown but not editable: they are the address the update is sent to.

## Editing values

Press `Enter` on a cell to edit it in place. The cell turns into a text field
with its value selected, as in a spreadsheet: typing replaces it, and an arrow,
`Home` or `End` drops the selection to edit the value instead. `Enter` again saves, `Escape` discards. An unchanged value runs no
query at all. The typed text is interpreted against the column's type, so a
numeric column stores a number rather than digits as text.

Editing needs a way to name exactly one row, so it is available only for tables
with a **primary key**. Elsewhere the panel says so instead of opening an
editor. Each edit is a single-row `UPDATE` addressed by that key; if the server
reports no row changed — the row was deleted, or its key changed — the panel
tells you to refresh instead of pretending the edit landed.

## Pagination

Rows are fetched in windows; only the current window is held in memory, so even
very large tables stay responsive. Moving past the end of a window loads the
next one automatically. The total row count (respecting the active filter) is
fetched in the background and appears in the status bar once ready.

## Connection recovery

If the database connection drops or a query fails fatally, the panel
shows a recovery dialog: **Reconnect** opens a fresh connection to the
same URL, **Close panel** closes the viewer. `Esc` dismisses the dialog
and leaves the last results visible. The panel never retries on its own,
so there is no error loop.

## Limitations (current)

- No arbitrary SQL: values are edited one cell at a time.
- Types beyond the common scalars (numeric, dates and times, JSON, arrays, UUID,
  enums and the like) are shown, edited and copied as the server's own text of
  them; a copied row quotes them as strings. A value that still cannot be read
  shows its type as `<type>`, never `NULL`, and a row whose primary key is one
  cannot be edited.
- Database selection is supported when the URL omits it; schema selection
  (PostgreSQL) still defaults to the current schema.
