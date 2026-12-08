#!/usr/bin/env python3
"""A stand-in for pi (`pi --mode rpc`) in checks: answers get_state and
get_commands as pi 1.8.0 does, and a prompt with a reply that quotes it.
A prompt with "run" in it first calls bash, asking through the extension
UI when started with an extension (Titan's gate), as pi does for it. Logs
its arguments and every record it gets to FAKE_PI_LOG."""
import json, os, sys, time

log = os.environ.get("FAKE_PI_LOG")
argv = sys.argv[1:]

def note(msg):
    if log:
        with open(log, "a") as f:
            f.write(json.dumps(msg) + "\n")

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def flag(name):
    return argv[argv.index(name) + 1] if name in argv else None

def update(event, total=0):
    send({"type": "message_update", "usage": {"totalTokens": total}, "assistantMessageEvent": event})

def reply(text):
    for word in ["Pi ", "heard: ", text]:
        update({"type": "text_delta", "contentIndex": 0, "delta": word})
        time.sleep(0.1)
    said = "Pi heard: " + text
    update({"type": "text_end", "contentIndex": 0, "content": said}, 2048)
    send({"type": "message_end", "message": {"role": "assistant", "content": [{"type": "text", "text": said}], "stopReason": "stop", "usage": {"totalTokens": 2048}}})
    send({"type": "agent_end", "messages": []})
    send({"type": "agent_settled", "aborted": False})

note({"argv": argv})
provider, _, model = (flag("--model") or "llama-cpp/fake-qwen").partition("/")
session = flag("--session-id") or "fake-pi-1"
calls = 0
waiting = None  # (ui id, tool call id, the prompt's text)

for line in sys.stdin:
    try:
        msg = json.loads(line)
    except ValueError:
        continue
    note(msg)
    kind, mid = msg.get("type"), msg.get("id")
    if kind == "get_state":
        send({"id": mid, "type": "response", "command": "get_state", "success": True, "data": {
            "model": {"id": model, "provider": provider, "contextWindow": 65536}, "sessionId": session, "isStreaming": False}})
    elif kind == "get_commands":
        send({"id": mid, "type": "response", "command": "get_commands", "success": True, "data": {
            "commands": [{"name": "fix-tests", "description": "Fix failing tests", "source": "prompt"}]}})
    elif kind == "prompt":
        text = msg.get("message", "")
        send({"id": mid, "type": "response", "command": "prompt", "success": True, "data": {"disposition": "started"}})
        send({"type": "agent_start"})
        if "run" not in text:
            reply(text)
            continue
        calls += 1
        call = {"type": "toolCall", "id": "c%d" % calls, "name": "bash", "arguments": {"command": "ls"}}
        update({"type": "toolcall_end", "contentIndex": 0, "toolCall": call}, 1024)
        send({"type": "message_end", "message": {"role": "assistant", "content": [call], "stopReason": "toolUse"}})
        send({"type": "tool_execution_start", "toolCallId": call["id"], "toolName": "bash", "args": call["arguments"]})
        if "--extension" in argv:
            ask = {"id": call["id"], "tool": "bash", "input": call["arguments"]}
            send({"type": "extension_ui_request", "id": "u%d" % calls, "method": "select", "title": "titan-permission:" + json.dumps(ask), "options": ["allow", "deny"]})
            waiting = ("u%d" % calls, call["id"], text)
        else:
            send({"type": "tool_execution_end", "toolCallId": call["id"], "toolName": "bash", "result": {"content": [{"type": "text", "text": "notes.txt"}]}, "isError": False})
            reply(text)
    elif kind == "extension_ui_response" and waiting and mid == waiting[0]:
        _, call_id, text = waiting
        waiting = None
        allowed = msg.get("value") == "allow"
        said = "notes.txt" if allowed else "The user said no."
        send({"type": "tool_execution_end", "toolCallId": call_id, "toolName": "bash", "result": {"content": [{"type": "text", "text": said}]}, "isError": not allowed})
        reply(("ran: " if allowed else "refused: ") + text)
    elif kind == "abort":
        waiting = None
        send({"id": mid, "type": "response", "command": "abort", "success": True})
        send({"type": "agent_settled", "aborted": True})
