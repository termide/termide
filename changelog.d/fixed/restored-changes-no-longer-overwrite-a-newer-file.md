- **Restored changes no longer overwrite a newer file**: when termide ended
  with unsaved changes and another program wrote the file before the next
  start, the changes came back without a word and a save replaced the newer
  text. The editor now shows `[changed on disk]` and refuses to save until you
  reload or save elsewhere, as for a file that changes while it is open.
