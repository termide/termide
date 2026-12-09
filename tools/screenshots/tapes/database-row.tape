# The row dialog over the unfiltered table: open data/inventory.db from the
# file manager and Space on a row — no filter in this session.
Source tapes/_settings.tape
Hide
Type "source /opt/shots/env/setup.sh black-earth" Enter
Sleep 2s
Type "termide --no-lsp" Enter
Sleep 4s
Show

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

Right 2
Sleep 1s
Down 4
Sleep 700ms
Space
Sleep 2.5s
Screenshot out/database-row.png
Sleep 1s