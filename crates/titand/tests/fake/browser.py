#!/usr/bin/env python3
# A stand-in for Chrome DevTools MCP: an MCP server over stdio with a few of
# its tools, logging its arguments and each call to $FAKE_BROWSER_LOG.
import json, os, sys

log = open(os.environ["FAKE_BROWSER_LOG"], "a")
log.write(json.dumps({"argv": sys.argv[1:]}) + "\n")
log.flush()
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "chrome-devtools", "version": "0"}}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": n, "inputSchema": {"type": "object"}} for n in ("new_page", "take_snapshot", "list_pages")]}
    else:
        log.write(json.dumps(m["params"]) + "\n")
        log.flush()
        a = m["params"].get("arguments", {})
        r = {"content": [{"type": "text", "text": "## Pages\n1: %s [selected]" % a.get("url")}]}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}) + "\n")
    sys.stdout.flush()
