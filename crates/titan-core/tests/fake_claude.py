#!/usr/bin/env python3
# A stand-in for `claude -p` speaking stream-json, for titan-core's tests
# (as Swift Titan's titan-probe does). Logs its argv and every line it gets
# to $FAKE_LOG; behaves per $FAKE_MODE:
#
#   auto   the first message ends with a Bash call auto mode's classifier
#          refused; later ones just end the turn
#   yolo   every message asks to use a tool (can_use_tool), and the turn
#          ends when it is answered; $FAKE_TOOL ({"tool_name", "input"} as
#          JSON) says which, an MCP grep otherwise
#   turns  each message echoes (isReplay) and runs a turn of FAKE_DELAY ms
#          that streams "reply to <text>". A message arriving during a turn
#          is folded into it, as Claude takes one in at its next tool step;
#          one starting with "/" is a slash command: never echoed, run as
#          its own turn after. An interrupt ends the turn with
#          error_during_execution.
#
# In any mode but yolo and auto, a message "mcp LABEL TOOL {json}" is a turn
# that calls TOOL on the MCP server --mcp-config names (titan's), as Claude
# Code does: started once, initialised, then tools/call. The answer goes to
# $FAKE_MCP_DIR/LABEL.json and, as text, into the tool result. TOOL as
# SERVER/TOOL calls another server the config names (e.g. browse/navigate).
# "sh LABEL CMD" runs CMD as the Bash tool would, into $FAKE_MCP_DIR/LABEL.txt.
# "ask {json}" asks the person with AskUserQuestion ({json} is its input),
# and the turn ends saying what was answered, or that it was refused.
import base64
import json, os, select, subprocess, sys, time

try:
    log = open(os.environ["FAKE_LOG"], "a")
except PermissionError:
    # In a Space's sandbox: its own Claude folder is ours to write.
    log = open(os.path.join(os.environ.get("CLAUDE_CONFIG_DIR", "/dev/null/x"), "fake.log"), "a")
mode = os.environ.get("FAKE_MODE", "turns")
delay = float(os.environ.get("FAKE_DELAY", "300")) / 1000


def rec(o):
    log.write(json.dumps(o) + "\n")
    log.flush()


def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()


def text_of(e):
    content = e.get("message", {}).get("content", [])
    if isinstance(content, str):
        return content
    return "".join(b.get("text", "") for b in content if b.get("type") == "text")


started = {"argv": sys.argv[1:], "cwd": os.getcwd(), "config": os.environ.get("CLAUDE_CONFIG_DIR"),
           "titan": {k: v for k, v in sorted(os.environ.items()) if k in ("TITAN_PANE", "TITAN_SOCKET")}}
rec(started)
# `claude plugin ...`, as /plugin runs it: says what it was asked, exits.
if sys.argv[1:2] == ["plugin"]:
    print("fake plugin " + " ".join(sys.argv[2:]) + " (NO_COLOR=" + os.environ.get("NO_COLOR", "") + ")")
    sys.exit(0)
# $FAKE_SESSION: its conversation's id, when a test needs one of its own.
session = os.environ.get("FAKE_SESSION", "fake-session")
if "--resume" in sys.argv:
    session = sys.argv[sys.argv.index("--resume") + 1]

# $FAKE_TRANSCRIPT=1: write each turn to a transcript where Claude Code
# keeps them, as compacting ahead reads them; replies report
# $FAKE_CONTEXT tokens of context.
def transcript_path(sid):
    root = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.expanduser("~/.claude")
    slug = "".join(c if c.isalnum() or c == "-" else "-" for c in os.getcwd())
    folder = os.path.join(root, "projects", slug)
    os.makedirs(folder, exist_ok=True)
    return os.path.join(folder, sid + ".jsonl")


def transcript_rows(sid):
    try:
        return [json.loads(l) for l in open(transcript_path(sid)) if l.strip()]
    except FileNotFoundError:
        return []


def write_rows(sid, rows, mode="a"):
    with open(transcript_path(sid), mode) as f:
        for r in rows:
            f.write(json.dumps(r) + "\n")


# A command trigger's filter (`claude -p ... --system-prompt "You sort lines..." PROMPT`):
# picks the numbered lines that say FAILED or ask a question ("?"), else NONE;
# $FAKE_FILTER=broken answers with nothing a filter can read.
if "-p" in sys.argv and "--system-prompt" in sys.argv and sys.argv[sys.argv.index("--system-prompt") + 1].startswith("You sort lines"):
    import re
    picked = [m.group(1) for m in re.finditer(r"^(\d+)\. (.*)$", sys.argv[-1], re.M) if "FAILED" in m.group(2) or "?" in m.group(2)]
    answer = "hmm" if os.environ.get("FAKE_FILTER") == "broken" else (",".join(picked) or "NONE")
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": answer}))
    sys.exit(0)

# `claude -p --output-format json --resume ID --fork-session
# --resume-session-at CUT /compact`: a compacted copy, cut at CUT.
if "-p" in sys.argv and sys.argv[-1] == "/compact" and "--fork-session" in sys.argv:
    time.sleep(float(os.environ.get("FAKE_COMPACT_DELAY", "0")))
    cut = sys.argv[sys.argv.index("--resume-session-at") + 1]
    copy_id = "compact-%d" % time.time_ns()
    kept = []
    for r in transcript_rows(session):
        kept.append(dict(r, sessionId=copy_id))
        if r.get("uuid") == cut:
            break
    kept += [{"type": "system", "subtype": "compact_boundary", "uuid": "b-" + copy_id, "sessionId": copy_id,
              "compactMetadata": {"trigger": "manual", "preTokens": 150000, "postTokens": 20000}},
             {"type": "user", "uuid": "s-" + copy_id, "sessionId": copy_id, "isCompactSummary": True,
              "message": {"role": "user", "content": "This session is being continued from a summary."}},
             {"type": "user", "uuid": "c-" + copy_id, "parentUuid": "s-" + copy_id, "sessionId": copy_id,
              "message": {"role": "user", "content": "/compact"}}]
    write_rows(copy_id, kept, "w")
    print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "session_id": copy_id, "total_cost_usd": 0.02}))
    sys.exit(0)
# Its MCP servers as Claude reports them: one connected with tools, one
# waiting on a sign-in, one that failed (:Titan mcp lists them).
send({"type": "system", "subtype": "init", "model": "claude-fake-1", "session_id": session,
      "tools": ["Bash", "Read", "mcp__titan__titan_do", "mcp__titan__worker_start"],
      "mcp_servers": [{"name": "titan", "status": "connected"},
                      {"name": "claude.ai Gmail", "status": "needs-auth"},
                      {"name": "broken", "status": "failed"}]})

turns = 0
blocked_once = False
folder = os.getcwd()
running = None  # [ends_at, [texts]]
asking = []  # the request id of a question still open
later = []  # slash commands waiting for the turn to end
buffer = b""


def build_with_proof(text):
    """$FAKE_PROOF: a builder whose task names a proof folder commits a file
    and leaves a manifest there, as a real builder would. A task with LIE in
    it claims a command passed that fails; with WEAK, its test passes
    without the change too."""
    marker = "Leave proof that it works in "
    # A report quotes the worker's task: it's for the agent, not a build.
    if not os.environ.get("FAKE_PROOF") or marker not in text or text.startswith("[Titan report]"):
        return
    folder = text.split(marker, 1)[1].split("/ (", 1)[0]
    name = "built-%d.txt" % time.time_ns()
    open(name, "w").write("built\n")
    # Its test: the file is there (or, WEAK, anything at all).
    test = name.replace(".txt", "-test.sh")
    open(test, "w").write("true\n" if "WEAK" in text else "test -f %s\n" % name)
    git = ["git", "-c", "user.name=fake", "-c", "user.email=fake@fake"]
    subprocess.run(git + ["add", name, test], check=True)
    subprocess.run(git + ["commit", "-q", "-m", "build " + name], check=True)
    head = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    # In a Space's sandbox /Users can't be read: the proof says so, and
    # Titan, running it again anywhere else, would see it fail.
    sandboxed = subprocess.run(["ls", "/Users"], capture_output=True).returncode != 0
    command = "sh " + test + (" && ! ls /Users >/dev/null 2>&1" if sandboxed else "")
    if "LIE" in text:
        command = "exit 3"
    os.makedirs(folder, exist_ok=True)
    for log in ("check.log", "suite.log"):
        open(os.path.join(folder, log), "w").write("ok\n")
    # A picture of what it built, with what to look at in it.
    open(os.path.join(folder, "page.png"), "wb").write(b"\x89PNG fake picture of " + name.encode())
    json.dump({"commit": head,
               "criteria": [{"criterion": "The file is built", "status": "met",
                             "evidence": [{"command": command, "exit": 0, "log": "check.log", "tests": [test]},
                                          {"picture": "page.png", "shows": "the page with its new line"}]}],
               "suite": {"command": "true", "exit": 0, "log": "suite.log"},
               "preview": {"command": "python3 -m http.server {port} --bind 127.0.0.1", "open": "/"},
               # Something left unproven stops a build being ready: only those
               # that aren't ready anyway leave one.
               "not_checked": ["a real Claude turn"] if ("LIE" in text or "WEAK" in text)
                              else ["looked at it in a real browser"] if "UNSURE" in text else []},
              open(os.path.join(folder, "manifest.json"), "w"))




def end_turn(subtype="success"):
    global running
    texts = running[1]
    running = None
    if subtype == "success":
        for t in texts:
            build_with_proof(t)
    # $FAKE_RATE_LIMIT: a rate_limit_info sent after each request, as
    # Claude Code does.
    if os.environ.get("FAKE_RATE_LIMIT"):
        send({"type": "rate_limit_event", "rate_limit_info": json.loads(os.environ["FAKE_RATE_LIMIT"])})
    reply = "reply to " + " + ".join(texts)
    if subtype == "success":
        for word in reply.split(" "):
            send({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
                                                    "delta": {"type": "text_delta", "text": word + " "}}})
        uuid = "msg-%d" % time.time_ns()
        send({"type": "assistant", "uuid": uuid,
              "message": {"role": "assistant", "content": [{"type": "text", "text": reply}],
                          "usage": {"input_tokens": int(os.environ.get("FAKE_CONTEXT", "100")), "output_tokens": 20}}})
        if os.environ.get("FAKE_TRANSCRIPT"):
            rows = transcript_rows(session)
            parent = rows[-1]["uuid"] if rows else None
            asked = "u-" + uuid
            # "cd DIR" moves it, as Bash's cd moves Claude Code; each row has the folder.
            global folder
            for t in texts:
                if t.startswith("cd "):
                    folder = os.path.join(folder, t[3:].strip())
            write_rows(session, [
                {"type": "user", "uuid": asked, "parentUuid": parent, "sessionId": session, "cwd": folder,
                 "message": {"role": "user", "content": " + ".join(texts)}},
                {"type": "assistant", "uuid": uuid, "parentUuid": asked, "sessionId": session, "cwd": folder,
                 "message": {"role": "assistant", "content": [{"type": "text", "text": reply}]}}])
    send({"type": "result", "subtype": subtype, "total_cost_usd": 0.01,
          "modelUsage": {"claude-fake-1": {"contextWindow": 200000}}})


def said(content, parent=None, role="assistant"):
    send({"type": role, "parent_tool_use_id": parent, "message": {"role": role, "content": content}})


def start_turn(text):
    global running
    # SLOW in a message: a long turn, to outlast a restart of Titan.
    running = [time.time() + delay + (20 if "SLOW" in text else 0), [text]]
    send({"type": "stream_event", "event": {"type": "content_block_start", "index": 0,
                                            "content_block": {"type": "text", "text": ""}}})


mcp_servers = {}
mcp_id = 0


def mcp_request(method, params, name="titan"):
    global mcp_id
    if name not in mcp_servers:
        config = json.loads(sys.argv[sys.argv.index("--mcp-config") + 1])
        server = config["mcpServers"][name]
        mcp_servers[name] = subprocess.Popen([server["command"]] + server["args"], stdin=subprocess.PIPE,
                                             stdout=subprocess.PIPE, text=True)
        mcp_request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                   "clientInfo": {"name": "fake-claude", "version": "1"}}, name)
        mcp_servers[name].stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
    mcp_id += 1
    mcp_servers[name].stdin.write(json.dumps({"jsonrpc": "2.0", "id": mcp_id, "method": method, "params": params}) + "\n")
    mcp_servers[name].stdin.flush()
    return json.loads(mcp_servers[name].stdout.readline())


def mcp_turn(text):
    _, label, tool, arguments = (text.split(" ", 3) + ["{}"])[:4]
    name, tool = tool.split("/", 1) if "/" in tool else ("titan", tool)
    use = "tu-" + label
    send({"type": "assistant", "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": use, "name": "mcp__%s__%s" % (name, tool), "input": json.loads(arguments)}]}})
    started = time.time()
    answer = mcp_request("tools/call", {"name": tool, "arguments": json.loads(arguments)}, name)
    answer["seconds"] = round(time.time() - started, 2)
    with open(os.path.join(os.environ["FAKE_MCP_DIR"], label + ".json"), "w") as f:
        json.dump(answer, f)
    result = answer.get("result", {})
    parts = [p.get("text") if p.get("type") == "text" else "<%s %s>" % (p.get("type"), p.get("mimeType"))
             for p in result.get("content", [])]
    send({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": use, "is_error": bool(result.get("isError")),
         "content": "\n".join(parts)[:2000]}]}})
    send({"type": "result", "subtype": "success", "total_cost_usd": 0})


def sh_turn(text):
    # "sh LABEL CMD": runs CMD as Claude's Bash tool does, a child of this
    # process; its output goes to $FAKE_MCP_DIR/LABEL.txt and the result.
    _, label, cmd = text.split(" ", 2)
    use = "tu-" + label
    send({"type": "assistant", "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": use, "name": "Bash", "input": {"command": cmd}}]}})
    out = subprocess.run(["/bin/sh", "-c", cmd], capture_output=True, text=True)
    said = out.stdout + out.stderr + "exit=%d\n" % out.returncode
    with open(os.path.join(os.environ["FAKE_MCP_DIR"], label + ".txt"), "w") as f:
        f.write(said)
    send({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": use, "is_error": out.returncode != 0, "content": said[:2000]}]}})
    send({"type": "result", "subtype": "success", "total_cost_usd": 0})


def picture_turn(text):
    # "picture PATH": reads the PNG at PATH as Claude's Read does an image,
    # and hands it back as a picture in the tool result.
    path = text.split(" ", 1)[1].strip()
    use = "tu-pic-%d" % time.time_ns()
    send({"type": "assistant", "message": {"role": "assistant", "content": [
        {"type": "tool_use", "id": use, "name": "Read", "input": {"file_path": path}}]}})
    data = base64.b64encode(open(path, "rb").read()).decode()
    send({"type": "user", "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": use, "content": [
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}}]}]}})
    send({"type": "result", "subtype": "success", "total_cost_usd": 0})


def on_message(e):
    global turns
    t = e.get("type")
    if t == "control_request":
        req = e.get("request", {})
        if req.get("subtype") == "initialize":
            send({"type": "control_response", "response": {"subtype": "success", "request_id": e["request_id"],
                  "response": {"commands": [{"name": "compact", "description": "Compact the conversation"},
                                            {"name": "clear", "description": "Clear"}]}}})
        elif req.get("subtype") == "interrupt" and running is not None:
            end_turn("error_during_execution")
        return
    if t == "control_response" and asking and e["response"].get("request_id") == asking[0]:
        answer = e["response"].get("response") or {}
        if answer.get("behavior") == "allow":
            said_back = "answered: " + json.dumps(answer.get("updatedInput", {}).get("answers", {}), sort_keys=True)
        else:
            said_back = "refused"
        asking.clear()
        send({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": said_back}]}})
        send({"type": "result", "subtype": "success", "total_cost_usd": 0})
        return
    if mode == "yolo":
        if t == "user":
            asked = json.loads(os.environ.get("FAKE_TOOL") or '{"tool_name": "mcp__fff__multi_grep", "input": {"patterns": ["x"]}}')
            send({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool", **asked}})
        elif t == "control_response" and e["response"].get("request_id") == "r1":
            send({"type": "result", "subtype": "success", "total_cost_usd": 0})
        return
    if t != "user":
        return
    if mode == "auto":
        turns += 1
        if turns == 1:
            cmd = "git push --force origin main"
            send({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": "tu1", "name": "Bash", "input": {"command": cmd}}]}})
            send({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "tu1", "is_error": True, "content":
                 "Permission for this action was denied by the Claude Code auto mode classifier. "
                 "Reason: [Git Destructive]. If you have other tasks that don't depend on this action, continue."}]}})
            send({"type": "result", "subtype": "success", "total_cost_usd": 0,
                  "permission_denials": [{"tool_name": "Bash", "tool_use_id": "tu1", "tool_input": {"command": cmd}}]})
        else:
            send({"type": "result", "subtype": "success", "total_cost_usd": 0})
        return
    text = text_of(e)
    # BLOCKME in a message (not a report): its turn ends at a Bash call auto
    # mode's classifier refused, as in auto mode, once per session.
    global blocked_once
    if "BLOCKME" in text and not text.startswith(("[Titan report]", "mcp ")) and not blocked_once and running is None:
        blocked_once = True
        send(dict(e, isReplay=True))
        cmd = "printf x > ~/proxy/.env"
        send({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": "tb1", "name": "Bash", "input": {"command": cmd}}]}})
        send({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "tb1", "is_error": True, "content":
             "Permission for this action was denied by the Claude Code auto mode classifier. "
             "Reason: [Outside Workspace]. If you have other tasks that don't depend on this action, continue."}]}})
        send({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": "I stopped: the proxy change was refused."}]}})
        send({"type": "result", "subtype": "success", "total_cost_usd": 0,
              "permission_denials": [{"tool_name": "Bash", "tool_use_id": "tb1", "tool_input": {"command": cmd}}]})
        return
    if text == "exit now":
        sys.exit(3)
    if text.startswith("mcp ") and running is None:
        send(dict(e, isReplay=True))
        mcp_turn(text)
        return
    if text.startswith("picture ") and running is None:
        send(dict(e, isReplay=True))
        picture_turn(text)
        return
    if text.startswith("sh ") and running is None:
        send(dict(e, isReplay=True))
        sh_turn(text)
        return
    if text.startswith("ask {") and running is None:
        send(dict(e, isReplay=True))
        asking.append("ask-%d" % time.time_ns())
        send({"type": "control_request", "request_id": asking[0], "request": {
            "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "tool_use_id": "tu-" + asking[0], "input": json.loads(text[4:])}})
        return
    if text.startswith("/"):
        if running is None:
            start_turn(text)
        else:
            later.append(text)
        return
    send(dict(e, isReplay=True))
    if running is None:
        start_turn(text)
        # As Claude Code does when a background task ends mid-turn: its
        # notification is folded in, echoed as if it were a message.
        if "background task" in text:
            send({"type": "user", "isReplay": True, "message": {"role": "user", "content":
                  "<task-notification>\n<task-id>bg1</task-id>\n<status>completed</status>\n</task-notification>"}})
    else:
        running[1].append(text)


while True:
    timeout = None
    if running is not None:
        timeout = max(0.0, running[0] - time.time())
    ready, _, _ = select.select([0], [], [], timeout)
    if ready:
        chunk = os.read(0, 65536)
        if not chunk:
            break
        buffer += chunk
        while b"\n" in buffer:
            line, buffer = buffer.split(b"\n", 1)
            if not line.strip():
                continue
            e = json.loads(line)
            rec(e)
            on_message(e)
    if running is not None and time.time() >= running[0]:
        end_turn()
        if later:
            start_turn(later.pop(0))
