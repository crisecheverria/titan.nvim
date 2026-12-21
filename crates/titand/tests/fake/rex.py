#!/usr/bin/env python3
# A stand-in for Rex's `rex` command, for titand's tests: logs each call to
# $FAKE_REX_LOG and answers as Rex does, from a block that "ran" its command.
# What the block shows and how its last command ended can be changed by
# putting {"shown": ..., "exit": ...} in $FAKE_REX_LOG.pane, both at once
# (written elsewhere, then renamed), so titand never sees one without the
# other.
import json, os, sys


def pane():
    path = os.environ["FAKE_REX_LOG"] + ".pane"
    return json.load(open(path)) if os.path.exists(path) else {}


args = [a for a in sys.argv[1:] if not a.startswith(("--autostart", "--color")) and a not in ("--timeout", "5s", "never")]
with open(os.environ["FAKE_REX_LOG"], "a") as log:
    log.write(json.dumps(args) + "\n")
cmd = args[0] if args else ""
if cmd == "split":
    print(json.dumps({"anchor_id": "block:anchor", "block_ids": ["block:fake-1"], "revision": 2}))
elif cmd == "capture":
    print(pane().get("shown", "$ echo hi\nhi\n"))
elif args[:2] == ["block", "call"]:
    print(json.dumps({"last_exit": {"exit_code": pane().get("exit", 0)}, "home": "/"}))
elif cmd in ("send", "focus") or args[:2] == ["block", "close"]:
    pass
else:
    sys.stderr.write("unknown: %s\n" % args)
    sys.exit(1)
