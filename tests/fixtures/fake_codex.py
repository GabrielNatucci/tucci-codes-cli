#!/usr/bin/env python3
"""Scripted stand-in for `codex app-server`, used ONLY by the live test suite.

It sits behind a real, isolated T3 server so approvals, questions, streaming and
failures can be exercised deterministically without calling any model.
The prompt picks the script: "aprovar", "perguntar", "lento", "falhar", "escape",
"formatar";
anything else is echoed back.
"""
import json
import sys
import threading
import time
import uuid

if "--version" in sys.argv:
    print("codex-cli 0.180.0")
    sys.exit(0)

MARKDOWN = """# Resumo da *mudança*

O **renderizador** agora entende `CommonMark` e [a documentação](https://example.com/um/caminho/bem/longo?com=parametros), além de texto ~~velho~~ novo.

## Passos

1. Ler o arquivo
2. Mudar o código
   - item aninhado com uma frase comprida o bastante para passar da largura do painel
     - mais fundo
- [x] testes
- [ ] revisão

> Citação com **ênfase**
> em duas linhas

> [!WARNING]
> Isto apaga dados.

```rust
fn main() {
    println!("olá, 世界");
}
```

| Arquivo | Linhas | Nota |
| :-- | --: | :-: |
| `ui.rs` | 601 | 🦀 ok |
| `markdown.rs` | 42 | novo |

Entidade &#27;]0;SEQUESTRADO&#7; inofensiva. <b>html</b>
"""

write_lock = threading.Lock()
pending = {}
interrupted = set()
models = {}


def send(message):
    with write_lock:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()


def notify(method, params):
    send({"method": method, "params": params})


def ask(method, params):
    """Server -> client request; blocks until T3 forwards the user's answer."""
    request_id = f"req-{uuid.uuid4()}"
    slot = {"event": threading.Event(), "result": None}
    pending[request_id] = slot
    send({"id": request_id, "method": method, "params": params})
    slot["event"].wait(600)
    return slot["result"] or {}


def now():
    return int(time.time())


def thread_record(thread_id, cwd):
    return {
        "id": thread_id, "sessionId": thread_id, "cliVersion": "0.180.0",
        "createdAt": now(), "updatedAt": now(), "cwd": cwd, "ephemeral": False,
        "modelProvider": "openai", "preview": "", "projectId": None,
        "source": "appServer", "status": {"type": "idle"}, "turns": [],
        "path": None, "gitInfo": None, "name": None,
    }


def thread_response(thread_id, params):
    cwd = params.get("cwd") or "/tmp"
    return {
        "thread": thread_record(thread_id, cwd), "cwd": cwd,
        "approvalPolicy": params.get("approvalPolicy") or "on-request",
        "approvalsReviewer": "user", "model": params.get("model") or "fake-model",
        "modelProvider": "openai", "reasoningEffort": "low",
        "sandbox": {"type": "readOnly"}, "serviceTier": None,
    }


def say(ids, text, pace=0.0):
    item = {"type": "agentMessage", "id": f"msg-{uuid.uuid4()}", "text": ""}
    notify("item/started", {**ids, "item": item, "startedAtMs": now() * 1000})
    for start in range(0, len(text), 12):
        if ids["turnId"] in interrupted:
            break
        chunk = text[start:start + 12]
        item["text"] += chunk
        notify("item/agentMessage/delta", {**ids, "itemId": item["id"], "delta": chunk})
        time.sleep(pace)
    notify("item/completed", {**ids, "item": item, "completedAtMs": now() * 1000})


def run_turn(ids, prompt):
    turn = {"id": ids["turnId"], "items": [], "status": "inProgress", "startedAt": now()}
    notify("turn/started", {"threadId": ids["threadId"], "turn": turn})
    status, error = "completed", None
    if "aprovar" in prompt:
        item_id = f"cmd-{uuid.uuid4()}"
        result = ask("item/commandExecution/requestApproval", {
            **ids, "itemId": item_id, "command": "touch aprovado.txt",
            "cwd": "/tmp", "reason": "teste de aprovação", "startedAtMs": now() * 1000,
        })
        say(ids, f"decisao={result.get('decision')}")
    elif "perguntar" in prompt:
        result = ask("item/tool/requestUserInput", {
            **ids, "itemId": f"ask-{uuid.uuid4()}", "isBlocking": True,
            "questions": [{
                "id": "cor", "header": "Cor", "question": "Qual cor?", "isOther": True,
                "options": [
                    {"label": "Azul", "description": "cor fria"},
                    {"label": "Verde", "description": "cor de folha"},
                ],
            }],
        })
        say(ids, "resposta=" + json.dumps(result.get("answers"), sort_keys=True))
    elif "lento" in prompt:
        say(ids, "trabalhando devagar " * 20, pace=0.25)
    elif "falhar" in prompt:
        status, error = "failed", {"message": "falha roteirizada"}
    elif "escape" in prompt:
        say(ids, "antes\x1b]0;SEQUESTRADO\x07\x1b[2J\x1b[31mdepois\x9b5n fim")
    elif "formatar" in prompt:
        say(ids, MARKDOWN)
    else:
        say(ids, f"eco: {prompt}", pace=0.02)
    if ids["turnId"] in interrupted:
        status, error = "interrupted", None
    notify("turn/completed", {"threadId": ids["threadId"], "turn": {
        **turn, "status": status, "error": error, "completedAt": now(), "durationMs": 1}})


def respond(method, params):
    if method == "initialize":
        return {"codexHome": "/tmp", "platformFamily": "unix", "platformOs": "linux",
                "userAgent": "fake-codex/0.180.0"}
    if method == "account/read":
        return {"account": {"type": "apiKey"}, "requiresOpenaiAuth": False}
    if method == "model/list":
        return {"data": [{
            "id": "fake-model", "model": "fake-model", "displayName": "Fake Model",
            "description": "scripted", "hidden": False, "isDefault": True,
            "defaultReasoningEffort": "low", "inputModalities": ["text"],
            "supportedReasoningEfforts": [{"reasoningEffort": "low", "description": "low"}],
        }], "nextCursor": None}
    if method == "config/read":
        return {"config": {}, "origins": {}, "layers": None}
    if method == "configRequirements/read":
        return {"requirements": None}
    if method == "thread/start":
        return thread_response(str(uuid.uuid4()), params)
    if method == "thread/resume":
        return thread_response(params["threadId"], params)
    if method == "turn/interrupt":
        interrupted.add(params["turnId"])
        for slot in pending.values():
            slot["event"].set()
        return {}
    if method == "turn/start":
        turn_id = str(uuid.uuid4())
        text = "\n".join(i.get("text", "") for i in params["input"] if i.get("type") == "text")
        ids = {"threadId": params["threadId"], "turnId": turn_id}
        threading.Timer(0.05, run_turn, (ids, text)).start()
        return {"turn": {"id": turn_id, "items": [], "status": "inProgress"}}
    if method.endswith("/list"):
        return {"data": [], "nextCursor": None}
    return None


for line in sys.stdin:
    if not line.strip():
        continue
    message = json.loads(line)
    if "method" not in message:
        slot = pending.pop(message.get("id"), None)
        if slot:
            slot["result"] = message.get("result")
            slot["event"].set()
        continue
    if "id" not in message:
        continue
    result = respond(message["method"], message.get("params") or {})
    if result is None:
        send({"id": message["id"], "error": {"code": -32601, "message": "not scripted"}})
    else:
        send({"id": message["id"], "result": result})
