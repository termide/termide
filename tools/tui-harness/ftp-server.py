#!/usr/bin/env python3
"""A small FTP server for scenarios: any login, one directory as its root.

Usage: ftp-server.py PORT ROOT [DELAY]

Loopback only. DELAY is how long, in seconds, each upload is kept waiting
before its data is read, so that a scenario can act while a copy runs.
"""

import os
import shutil
import socket
import socketserver
import stat
import sys
import time
from pathlib import Path

ROOT = Path()
DELAY = 0.0


class Session(socketserver.StreamRequestHandler):
    def say(self, line):
        self.wfile.write(f"{line}\r\n".encode())

    def path(self, arg):
        name = os.path.normpath(os.path.join(self.cwd, arg))
        return ROOT / name.lstrip("/")

    def data(self):
        conn, _ = self.passive.accept()
        return conn

    def handle(self):
        self.cwd = "/"
        self.passive = None
        self.renamed = None
        self.say("220 harness")
        for raw in self.rfile:
            verb, _, arg = raw.decode().rstrip("\r\n").partition(" ")
            command = getattr(self, f"do_{verb.lower()}", None)
            if command is None:
                self.say("502 not implemented")
                continue
            try:
                command(arg)
            except OSError as e:
                self.say(f"550 {e.strerror}")
            if verb.upper() == "QUIT":
                return

    def do_user(self, _):
        self.say("331 password")

    def do_pass(self, _):
        self.say("230 in")

    def do_type(self, _):
        self.say("200 ok")

    def do_quit(self, _):
        self.say("221 bye")

    def do_noop(self, _):
        self.say("200 ok")

    def do_pwd(self, _):
        self.say(f'257 "{self.cwd}"')

    def do_cwd(self, arg):
        if not self.path(arg).is_dir():
            self.say("550 no such directory")
            return
        self.cwd = os.path.normpath(os.path.join(self.cwd, arg))
        self.say("250 ok")

    def listen(self):
        if self.passive:
            self.passive.close()
        self.passive = socket.create_server(("127.0.0.1", 0))
        return self.passive.getsockname()[1]

    def do_pasv(self, _):
        port = self.listen()
        self.say(f"227 passive (127,0,0,1,{port >> 8},{port & 255})")

    def do_epsv(self, _):
        self.say(f"229 passive (|||{self.listen()}|)")

    def do_list(self, arg):
        where = self.path(arg)
        entries = sorted(where.iterdir()) if where.is_dir() else [where]
        lines = []
        for entry in entries:
            st = entry.stat()
            when = time.strftime("%b %d %H:%M", time.gmtime(st.st_mtime))
            mode = stat.filemode(st.st_mode)
            lines.append(f"{mode} 1 demo demo {st.st_size} {when} {entry.name}\r\n")
        self.say("150 here")
        with self.data() as conn:
            conn.sendall("".join(lines).encode())
        self.say("226 done")

    def do_retr(self, arg):
        body = self.path(arg).read_bytes()
        self.say("150 here")
        with self.data() as conn:
            conn.sendall(body)
        self.say("226 done")

    def do_stor(self, arg):
        with open(self.path(arg), "wb") as target:
            self.say("150 go")
            with self.data() as conn:
                time.sleep(DELAY)
                shutil.copyfileobj(conn.makefile("rb"), target)
        self.say("226 done")

    def do_size(self, arg):
        path = self.path(arg)
        self.say(f"213 {path.stat().st_size}" if path.is_file() else "550 not a file")

    def do_mdtm(self, arg):
        when = time.gmtime(self.path(arg).stat().st_mtime)
        self.say(time.strftime("213 %Y%m%d%H%M%S", when))

    def do_mkd(self, arg):
        self.path(arg).mkdir()
        self.say(f'257 "{arg}"')

    def do_rmd(self, arg):
        self.path(arg).rmdir()
        self.say("250 ok")

    def do_dele(self, arg):
        self.path(arg).unlink()
        self.say("250 ok")

    def do_rnfr(self, arg):
        self.renamed = self.path(arg)
        self.renamed.lstat()
        self.say("350 to what")

    def do_rnto(self, arg):
        self.renamed.rename(self.path(arg))
        self.say("250 ok")


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


if __name__ == "__main__":
    ROOT = Path(sys.argv[2])
    DELAY = float(sys.argv[3]) if len(sys.argv) > 3 else 0.0
    Server(("127.0.0.1", int(sys.argv[1])), Session).serve_forever()
