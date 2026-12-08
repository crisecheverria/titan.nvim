#!/usr/bin/env python3
# A stand-in for `claude -p` that floods: for the Neovim feed speed test.
# Each message runs a turn of $FLOOD_TOOLS tool calls (Bash and Read, with
# long results), then streams a long Markdown reply in $FLOOD_DELTAS small
# deltas, $FLOOD_GAP_MS apart (0: as fast as it can write). "stop" in a
# message ends it at once; an interrupt ends the turn.
import json, os, select, sys, time

tools = int(os.environ.get("FLOOD_TOOLS", "40"))
deltas = int(os.environ.get("FLOOD_DELTAS", "3000"))
gap = float(os.environ.get("FLOOD_GAP_MS", "2")) / 1000
session = "flood-%d" % os.getpid()
stop = False


def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()


def poll():
    """Reads a control message waiting on stdin, if any: an interrupt stops the turn."""
    global stop
    while select.select([sys.stdin], [], [], 0)[0]:
        line = sys.stdin.readline()
        if not line:
            sys.exit(0)
        e = json.loads(line)
        if e.get("type") == "control_request" and e["request"].get("subtype") == "interrupt":
            stop = True


def turn(text):
    global stop
    stop = False
    n = 0
    for i in range(tools):
        poll()
        if stop:
            break
        use = "t%d-%d" % (time.time_ns(), i)
        if i % 2:
            call = {"type": "tool_use", "id": use, "name": "Bash",
                    "input": {"command": "npm test -- client --run %d" % i, "description": "Run the client tests"}}
            out = "\n".join("PASS src/thing%d.test.ts (%d ms)" % (k, k * 7) for k in range(60))
        else:
            call = {"type": "tool_use", "id": use, "name": "Read", "input": {"file_path": "/project/src/file%d.ts" % i}}
            out = "\n".join("%4d  export const value%d = compute(%d) // a line of code" % (k, k, k) for k in range(200))
        send({"type": "assistant", "message": {"role": "assistant", "content": [call]}})
        send({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": use, "content": out}]}})
        if gap:
            time.sleep(gap * 5)
    words = []
    para = 0
    for i in range(deltas):
        if i % 200 == 0:
            poll()
            if stop:
                break
        if i % 60 == 0:
            para += 1
            word = "\n\n## Part %d\n\nSome `code`, a **bold** word and " % para if para % 3 == 0 else "\n\n- point %d: " % para
        else:
            word = "word%d " % i
        words.append(word)
        send({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
                                                "delta": {"type": "text_delta", "text": word}}})
        if gap:
            time.sleep(gap)
    reply = "".join(words) or "stopped"
    send({"type": "assistant", "uuid": "msg-%d" % time.time_ns(),
          "message": {"role": "assistant", "content": [{"type": "text", "text": reply}],
                      "usage": {"input_tokens": 1000, "output_tokens": len(words)}}})
    send({"type": "result", "subtype": "error_during_execution" if stop else "success", "total_cost_usd": 0,
          "duration_ms": 1, "is_error": False, "num_turns": 1, "session_id": session})


send({"type": "system", "subtype": "init", "model": "claude-flood-1", "session_id": session})
for line in sys.stdin:
    e = json.loads(line)
    t = e.get("type")
    if t == "control_request":
        req = e.get("request", {})
        if req.get("subtype") == "initialize":
            send({"type": "control_response", "response": {"subtype": "success", "request_id": e["request_id"],
                                                           "response": {"commands": [{"name": "compact", "description": "Compact the conversation"}]}}})
        continue
    if t == "user":
        send(dict(e, isReplay=True))
        content = e["message"]["content"]
        text = content if isinstance(content, str) else " ".join(c.get("text", "") for c in content if isinstance(c, dict))
        turn(text)
