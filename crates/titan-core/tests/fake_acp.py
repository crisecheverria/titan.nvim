#!/usr/bin/env python3
"""A stand-in for an ACP agent (`agy acp`) in checks: answers initialize,
session/new and session/load as agy 1.5.14 does, and a prompt with a
thought, a finished command and a reply that quotes the prompt. Logs every
message it gets to FAKE_ACP_LOG."""
import json, os, sys, time

log = os.environ.get("FAKE_ACP_LOG")

def note(msg):
    if log:
        with open(log, "a") as f:
            f.write(json.dumps(msg) + "\n")

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

def update(session, body):
    send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": body}})

EARLIER = {"session/load": {"user_message_chunk": "what I asked before", "agent_message_chunk": "what I said before"}}

def replay(session, said):
    for kind, text in said.items():
        update(session, {"sessionUpdate": kind, "content": {"type": "text", "text": text}})

for line in sys.stdin:
    try:
        msg = json.loads(line)
    except ValueError:
        continue
    note(msg)
    method, mid, params = msg.get("method"), msg.get("id"), msg.get("params", {})
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}})
    elif method in ("session/new", "session/load"):
        session = params.get("sessionId", "fake-s1")
        replay(session, EARLIER.get(method, {}))
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "sessionId": session,
            "models": {"availableModels": [{"modelId": "gemini-4-neon", "name": "Gemini 4 Neon"}], "currentModelId": "gemini-4-neon"},
            "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}, {"id": "auto"}]}}})
        update(session, {"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "goal", "description": "Run until the goal is done."}]})
    elif method == "session/prompt":
        session = params["sessionId"]
        text = " ".join(b.get("text", "") for b in params.get("prompt", []))
        update(session, {"sessionUpdate": "usage_update", "used": 2048, "size": 1048576})
        update(session, {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "Looking at the folder."}})
        time.sleep(0.2)
        update(session, {"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "title": "List the folder", "status": "in_progress", "rawInput": {"command": "ls"}})
        update(session, {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "notes.txt"}}]})
        for word in ["Antigravity ", "heard: ", text]:
            update(session, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": word}})
            time.sleep(0.1)
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
    elif mid is not None and method:
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
