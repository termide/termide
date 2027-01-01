- **A row edit stays in the table it was made in**: opening another table
  while the changes of a database row were still being saved sent the rest of
  them to the row with the same key there. They now go to the row they were
  made in, and to no other database when another one is opened: the panel
  then says the edit was not saved.
