# Password Vault

Termide keeps the passwords of remote connections in an encrypted vault
protected by a master password, so bookmarks and saved layouts never have
to contain them.

The vault serves:

- **Remote file systems** — SFTP, FTP, FTPS, SMB (see [VFS](vfs.md)),
  and the passphrases of the SSH keys SFTP logs in with.
- **Databases** — PostgreSQL and MySQL (see [Database Viewer](database.md)).
- **Git over HTTPS** — user name and password or token for push, pull and
  fetch.
- **Git over SSH** — the passphrase of your SSH key.
- **AI connections** — the API key of an agent connection (see
  [Coding Agent](agent.md#configuring-a-model)).

## How it works

1. A connection is refused: SFTP after the SSH agent and keys, FTP after
   the anonymous login, SMB or a database without a password, git
   without credentials.
2. If the vault holds a password for that server and user, Termide uses it.
   When the vault is locked, it asks for the master password first.
3. Otherwise Termide asks for the password. Tick **Save in password vault**
   to keep it.
4. A password you asked to keep is saved only after the server accepted it,
   so a typo never lands in the vault.
5. The first save creates the vault. You choose the master password and
   type it twice.

If a stored password is refused, for example because it was changed on the
server, Termide asks again. The checkbox is ticked already, so the new
password replaces the old one.

Cancelling the master password prompt does not cancel the connection.
Termide asks for the login password itself instead.

Passwords are filed by server: scheme, host and port (default ports are
left out) plus the user name. A database password belongs to the server
login, not to one database, so switching databases in a panel keeps
finding it. The passphrase of the SSH key used by git is kept as one entry;
an SFTP key's passphrase is filed by the key's path.

## Bookmarks with a password in the URL

When you add or edit a bookmark whose URL contains a password
(`postgres://user:secret@host/db`), Termide offers to move the password into
the vault. Answer **Yes**:

- the password is stored in the vault;
- once it is stored, the bookmark is rewritten without it.

Project bookmarks (`.termide/bookmarks.toml`) can then be committed safely.

## API keys of AI connections

An agent connection's API key is kept as one entry under the connection's
name. It differs from a server password:

- it is stored when you enter it in the connection's **API key** field, not
  after a server accepted it;
- cancelling the master password prompt fails the request instead of asking
  for the key;
- renaming the connection moves the entry and deleting it removes the entry;
- a key in the variable named by `api_key_env` comes first.

See [Coding Agent](agent.md#configuring-a-model) for the details.

## Locking

The unlocked vault locks itself after 15 minutes without use. Change the
delay in **Settings → VFS → Lock password vault after**, or in `config.toml`:

```toml
[vault]
lock_after_mins = 15   # 0 keeps it unlocked until termide exits
```

**Lock password vault** in the command palette locks it at once.

Locking takes the master key out of memory, not the secrets already handed
out: an API key a connection has used and the passphrase of an SSH key stay
in termide's memory until it exits.

A [detached instance](detached-instances.md) holds the unlocked vault in the
server process; clients never receive it.

## The vault file

The vault is `~/.config/termide/vault.toml` on Linux, `~/Library/Application Support/termide/vault.toml` on macOS, `%APPDATA%\termide\vault.toml` on Windows (owner-only permissions). There
is one vault per user, never one per project.

- **Secrets are encrypted.** They are sealed to an X25519 key pair, using
  ephemeral X25519, HKDF-SHA256 and XChaCha20-Poly1305. The private key is
  encrypted with a key derived from the master password by Argon2id
  (64 MiB, 3 passes).
- **Saving needs no unlock.** Only the public key is used for it, so
  Termide asks for the master password only when a stored password is
  actually needed.
- **Metadata is readable.** Kind, server and user name are stored in
  clear, so Termide can tell whether a password exists without unlocking.
  They are bound to the encrypted secret: an edited entry fails to decrypt
  instead of sending the password to another host.
- **Concurrent writes are safe.** Several Termide processes may share the
  vault. Writes are atomic and serialised by a lock file.

**A forgotten master password cannot be recovered.** Delete `vault.toml` to
start over; the stored passwords are lost with it. A termide that is running
notices: the next password it saves asks for a new master password.

## What it protects against

The vault protects passwords from anyone who reads your config files,
backups, synced dotfiles or a repository a bookmark file was committed to.

It does not protect against a program running as your user while the vault
is unlocked: such a program can read Termide's memory or log your
keystrokes.

While the vault is unlocked, its private key is kept out of swap, and on
Linux out of core dumps, if the system allows it; if not, the vault unlocks
all the same. This does not cover the passwords and keys already handed out,
brief copies made while a secret is decrypted, or hibernation, which writes
all memory to disk. Encrypt the disk to protect against those.

## Limitations

- An FTP URL without a user name logs in anonymously, and its prompt asks
  for a password only. Put the user in the URL (`ftp://user@host`).
- There is no list or editor of the stored entries yet. To remove one,
  delete the vault file.
- Encrypted archive passwords are not stored.
