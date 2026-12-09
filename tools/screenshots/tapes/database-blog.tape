# Database viewer tape for the "A database viewer in your terminal" blog post:
# the grid with an applied filter. Same project and flow as database.tape, on
# the black-earth theme. The row dialog is its own tape (database-row.tape):
# the filter dialog remembers its values, so clearing them in one session is
# fiddly.
Source tapes/_settings.tape
Hide
Type "source /opt/shots/env/setup.sh black-earth" Enter
Sleep 2s
Type "termide --no-lsp" Enter
Sleep 4s
Show

# Open data/inventory.db from the file manager, panel in the first column.
Down 3
Sleep 800ms
Right
Sleep 1.2s
Down
Sleep 1s
Enter
Sleep 2s
Source tapes/_widen.tape
Sleep 2s

# --- out/database-filter.png: Ctrl+F on the category column, "paint" applied
Right 2
Sleep 1s
Ctrl+f
Sleep 1.5s
Type@140ms "paint"
Sleep 1.5s
Enter
Sleep 3s
Screenshot out/database-filter.png
Sleep 1s