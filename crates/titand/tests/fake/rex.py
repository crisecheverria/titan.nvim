#!/usr/bin/env python3
# A stand-in for Rex's `rex` command, for titand's tests: logs each call to
# $FAKE_REX_LOG and answers as Rex does, from a block that "ran" its command.
# What the block shows and how its last command ended can be changed by
# writing $FAKE_REX_LOG.shown and $FAKE_REX_LOG.exit.
import json, os, sys

args = [a for a in sys.argv[1:] if not a.startswith(("--autostart", "--color")) and a not in ("--timeout", "5s", "never")]
with open(os.environ["FAKE_REX_LOG"], "a") as log:
    log.write(json.dumps(args) + "\n")
cmd = args[0] if args else ""
if cmd == "split":
    print(json.dumps({"anchor_id": "block:anchor", "block_ids": ["block:fake-1"], "revision": 2}))
elif cmd == "capture":
    shown = os.environ["FAKE_REX_LOG"] + ".shown"
    print(open(shown).read() if os.path.exists(shown) else "$ echo hi\nhi\n")
elif args[:2] == ["block", "call"]:
    code = os.environ["FAKE_REX_LOG"] + ".exit"
    print(json.dumps({"last_exit": {"exit_code": int(open(code).read()) if os.path.exists(code) else 0}, "home": "/"}))
elif cmd in ("send", "focus") or args[:2] == ["block", "close"]:
    pass
else:
    sys.stderr.write("unknown: %s\n" % args)
    sys.exit(1)
