#!/usr/bin/env python3
"""Append the name of every file termide says was saved to saves.log beside it."""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from termide_plugin import Plugin  # noqa: E402

plugin = Plugin()


@plugin.on("file/saved")
def saved(params):
    path = params["path"]
    with open(os.path.join(os.path.dirname(path), "saves.log"), "a") as log:
        log.write(os.path.basename(path) + "\n")


plugin.run()
