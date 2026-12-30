# Tour only: hide, quit termide (Left and Enter answer Yes to the quit
# confirmation that a running terminal or an unsaved file raises; with no
# prompt they land on an empty shell line),
# rebuild the project and configuration from scratch and start termide again.
Hide
Alt+q
Sleep 800ms
Left
Enter
Sleep 1s
Type "source /opt/shots/env/setup.sh" Enter
Sleep 2s
Type "termide --no-lsp" Enter
Sleep 3s
