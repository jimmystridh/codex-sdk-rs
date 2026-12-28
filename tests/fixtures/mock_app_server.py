from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path
from typing import Any


capture_path = Path(os.environ["MOCK_CODEX_CAPTURE"])
thread_counter = 0
turn_counter = 0
account: dict[str, Any] | None = None
thread_names: dict[str, str] = {}
pending_approvals: dict[str | int, tuple[str, str, str]] = {}
pending_join: tuple[str, str] | None = None
runtime_version = os.environ.get("MOCK_CODEX_VERSION", "0.153.4")


startup_mode = os.environ.get("MOCK_CODEX_STARTUP_MODE")
if startup_mode == "invalid-json":
    print("not-json", flush=True)
    raise SystemExit
if startup_mode == "scalar-json":
    print("true", flush=True)
    raise SystemExit
if startup_mode == "stderr":
    for index in range(405):
        print(f"stderr-{index}", file=sys.stderr, flush=True)
if startup_mode == "binary-stderr":
    sys.stderr.buffer.write(b"\xff\n" + (b"x" * 80 + b"\n") * 10_000)
    sys.stderr.flush()


def send(message: dict[str, Any]) -> None:
    print(json.dumps(message, separators=(",", ":")), flush=True)


def record(message: dict[str, Any]) -> None:
    with capture_path.open("a", encoding="utf-8") as capture:
        capture.write(json.dumps(message, separators=(",", ":")) + "\n")


def thread_record(thread_id: str, *, turns: list[dict[str, Any]] | None = None) -> dict[str, Any]:
    return {
        "agentNickname": None,
        "agentRole": None,
        "cliVersion": runtime_version,
        "createdAt": 1,
        "cwd": os.getcwd(),
        "ephemeral": False,
        "forkedFromId": None,
        "gitInfo": None,
        "id": thread_id,
        "modelProvider": "mock",
        "name": thread_names.get(thread_id),
        "parentThreadId": None,
        "path": f"/tmp/{thread_id}.jsonl",
        "preview": "mock thread",
        "recencyAt": 1,
        "sessionId": f"session-{thread_id}",
        "source": "appServer",
        "status": {"type": "idle"},
        "threadSource": "user",
        "turns": turns or [],
        "updatedAt": 2,
    }


def turn_record(
    turn_id: str,
    status: str,
    *,
    error: dict[str, Any] | None = None,
) -> dict[str, Any]:
    return {
        "completedAt": 2 if status != "inProgress" else None,
        "durationMs": 1000 if status != "inProgress" else None,
        "error": error,
        "id": turn_id,
        "items": [],
        "itemsView": "full",
        "startedAt": 1,
        "status": status,
    }


def token_usage() -> dict[str, Any]:
    breakdown = {
        "cachedInputTokens": 1,
        "inputTokens": 2,
        "outputTokens": 3,
        "reasoningOutputTokens": 4,
        "totalTokens": 9,
    }
    return {
        "last": breakdown,
        "modelContextWindow": 200_000,
        "total": breakdown,
    }


def emit_turn(thread_id: str, turn_id: str, prompt: str) -> None:
    if prompt == "fail":
        send(
            {
                "method": "turn/completed",
                "params": {
                    "threadId": thread_id,
                    "turn": turn_record(
                        turn_id,
                        "failed",
                        error={"message": "mock failure"},
                    ),
                },
            }
        )
        return
    if prompt == "future-status":
        send(
            {
                "method": "turn/completed",
                "params": {
                    "threadId": thread_id,
                    "turn": turn_record(turn_id, "paused"),
                },
            }
        )
        return

    if prompt == "commentary":
        text = "not final"
        phase = "commentary"
    elif prompt == "empty":
        text = ""
        phase = "final_answer"
    elif prompt == "phase-less":
        text = "legacy final"
        phase = None
    else:
        text = f"reply:{prompt}"
        phase = "final_answer"

    item = {
        "id": f"item-{turn_id}",
        "memoryCitation": None,
        "phase": phase,
        "text": text,
        "type": "agentMessage",
    }
    send(
        {
            "method": "turn/started",
            "params": {
                "threadId": thread_id,
                "turn": turn_record(turn_id, "inProgress"),
            },
        }
    )
    midpoint = len(text) // 2
    for delta in (text[:midpoint], text[midpoint:]):
        if delta:
            send(
                {
                    "method": "item/agentMessage/delta",
                    "params": {
                        "delta": delta,
                        "itemId": item["id"],
                        "threadId": thread_id,
                        "turnId": turn_id,
                    },
                }
            )
    send(
        {
            "method": "item/completed",
            "params": {
                "completedAtMs": 2_000,
                "item": item,
                "threadId": thread_id,
                "turnId": turn_id,
            },
        }
    )
    send(
        {
            "method": "thread/tokenUsage/updated",
            "params": {
                "threadId": thread_id,
                "tokenUsage": token_usage(),
                "turnId": turn_id,
            },
        }
    )
    send(
        {
            "method": "turn/completed",
            "params": {
                "threadId": thread_id,
                "turn": turn_record(turn_id, "completed"),
            },
        }
    )


for raw_line in sys.stdin:
    message = json.loads(raw_line)
    record(message)
    method = message.get("method")
    request_id = message.get("id")
    params = message.get("params") or {}

    if method is None:
        if request_id in pending_approvals:
            thread_id, turn_id, prompt = pending_approvals.pop(request_id)
            emit_turn(thread_id, turn_id, prompt)
        continue
    if request_id is None:
        continue

    if method == "initialize":
        if os.environ.get("MOCK_CODEX_INVALID_METADATA"):
            send({"id": request_id, "result": {}})
            continue
        send(
            {
                "id": request_id,
                "result": {
                    "platformFamily": "unix",
                    "platformOs": "macos",
                    "serverInfo": {"name": "codex-cli", "version": runtime_version},
                    "userAgent": f"codex-cli/{runtime_version}",
                },
            }
        )
        send(
            {
                "method": "warning",
                "params": {"message": "mock warning"},
            }
        )
    elif method == "account/login/start":
        login_type = params["type"]
        if os.environ.get("MOCK_CODEX_WRONG_LOGIN_TYPE"):
            send({"id": request_id, "result": {"type": "apiKey"}})
            continue
        if os.environ.get("MOCK_CODEX_SWAPPED_LOGIN_TYPES"):
            login_type = "chatgptDeviceCode" if login_type == "chatgpt" else "chatgpt"
        if os.environ.get("MOCK_CODEX_NUMERIC_USER_CODE"):
            send(
                {
                    "id": request_id,
                    "result": {
                        "loginId": "login-device",
                        "type": "chatgptDeviceCode",
                        "userCode": 12345678,
                        "verificationUrl": "https://example.test/device",
                    },
                }
            )
            continue
        if login_type == "apiKey":
            account = {"type": "apiKey"}
            send({"id": request_id, "result": {"type": "apiKey"}})
        elif login_type == "chatgpt":
            login_id = "login-browser"
            send(
                {
                    "id": request_id,
                    "result": {
                        "authUrl": "https://example.test/login",
                        "loginId": login_id,
                        "type": "chatgpt",
                    },
                }
            )
            send(
                {
                    "method": "account/login/completed",
                    "params": {"error": None, "loginId": login_id, "success": True},
                }
            )
        elif login_type == "chatgptDeviceCode":
            login_id = "login-device"
            send(
                {
                    "id": request_id,
                    "result": {
                        "loginId": login_id,
                        "type": "chatgptDeviceCode",
                        "userCode": "ABCD-EFGH",
                        "verificationUrl": "https://example.test/device",
                    },
                }
            )
            send(
                {
                    "method": "account/login/completed",
                    "params": {"error": None, "loginId": login_id, "success": True},
                }
            )
    elif method == "account/login/cancel":
        send({"id": request_id, "result": {"status": "canceled"}})
    elif method == "account/read":
        send(
            {
                "id": request_id,
                "result": {
                    "account": account,
                    "requiresOpenaiAuth": False,
                },
            }
        )
    elif method == "account/rateLimits/read":
        window = {"usedPercent": 37, "windowDurationMins": 300, "resetsAt": 123456}
        snapshot = {"primary": window, "secondary": None, "future": True}
        send({"id": request_id, "result": {
            "rateLimits": snapshot, "rateLimitsByLimitId": {"codex": snapshot},
        }})
    elif method == "thread/inject_items":
        if os.environ.get("MOCK_NO_INJECT"):
            send({"id": request_id, "error": {"code": -32601, "message": "Method not found"}})
        else:
            send({"id": request_id, "result": {}})
    elif method == "account/logout":
        account = None
        send({"id": request_id, "result": {}})
    elif method == "thread/start":
        thread_counter += 1
        thread_id = f"thread-{thread_counter}"
        send({"id": request_id, "result": {"thread": thread_record(thread_id)}})
    elif method == "thread/list":
        data = [thread_record(f"thread-{index}") for index in range(1, thread_counter + 1)]
        send(
            {
                "id": request_id,
                "result": {
                    "backwardsCursor": "back",
                    "data": data,
                    "nextCursor": None,
                },
            }
        )
    elif method == "thread/read":
        thread_id = params["threadId"]
        turns = [turn_record("persisted-turn", "completed")] if params["includeTurns"] else []
        send(
            {
                "id": request_id,
                "result": {"thread": thread_record(thread_id, turns=turns)},
            }
        )
    elif method == "thread/resume":
        send(
            {
                "id": request_id,
                "result": {"thread": thread_record(params["threadId"])},
            }
        )
    elif method == "thread/fork":
        thread_counter += 1
        thread_id = f"thread-{thread_counter}"
        send({"id": request_id, "result": {"thread": thread_record(thread_id)}})
    elif method == "thread/unsubscribe":
        thread_id = params["threadId"]
        status = {
            "missing": "notLoaded",
            "other": "notSubscribed",
            "future": "unknown",
        }.get(thread_id, "unsubscribed")
        send({"id": request_id, "result": {"status": status}})
        if status == "unsubscribed":
            send({"method": "thread/closed", "params": {"threadId": thread_id}})
    elif method == "thread/archive":
        send({"id": request_id, "result": {}})
    elif method == "thread/unarchive":
        send(
            {
                "id": request_id,
                "result": {"thread": thread_record(params["threadId"])},
            }
        )
    elif method == "thread/name/set":
        thread_names[params["threadId"]] = params["name"]
        send({"id": request_id, "result": {}})
    elif method == "thread/compact/start":
        for thread in ("another-thread", params["threadId"]):
            for event, status in (("started", "inProgress"), ("completed", "completed")):
                send({
                    "method": "turn/" + event,
                    "params": {
                        "threadId": thread,
                        "turn": turn_record("compact-" + thread, status),
                    },
                })
        send({"id": request_id, "result": {}})
    elif method == "model/list":
        if os.environ.get("MOCK_CODEX_MODEL_ERROR"):
            send(
                {
                    "id": request_id,
                    "error": {
                        "code": -32602,
                        "data": {"field": "includeHidden"},
                        "message": "invalid model request",
                    },
                }
            )
            continue
        send(
            {
                "id": request_id,
                "result": {
                    "data": [
                        {
                            "additionalSpeedTiers": [],
                            "availabilityNux": None,
                            "defaultReasoningEffort": "medium",
                            "defaultServiceTier": None,
                            "description": "Mock model",
                            "displayName": "Mock",
                            "hidden": False,
                            "id": "mock",
                            "inputModalities": ["text", "image"],
                            "isDefault": True,
                            "model": "mock",
                            "serviceTiers": [],
                            "supportedReasoningEfforts": [
                                {
                                    "description": "High",
                                    "reasoningEffort": "high",
                                }
                            ],
                            "supportsPersonality": True,
                            "upgrade": None,
                            "upgradeInfo": None,
                        }
                    ],
                    "nextCursor": None,
                },
            }
        )
    elif method == "turn/start":
        thread_id = params["threadId"]
        prompt = (
            params["input"][0].get("text", "")
            if params["input"]
            else params.get("toolOutput", {}).get("output", "external")
        )
        if not isinstance(prompt, str):
            prompt = "external"
        if params.get("toolOutput") is not None and pending_join is not None:
            pending_thread_id, turn_id = pending_join
            pending_join = None
            send(
                {
                    "id": request_id,
                    "result": {"turn": turn_record(turn_id, "inProgress")},
                }
            )
            emit_turn(pending_thread_id, turn_id, prompt)
            continue
        turn_counter += 1
        turn_id = f"turn-{turn_counter}"
        send(
            {
                "id": request_id,
                "result": {"turn": turn_record(turn_id, "inProgress")},
            }
        )
        if prompt == "join-active":
            pending_join = (thread_id, turn_id)
        elif prompt == "approval" or prompt.startswith("request:"):
            if prompt == "approval":
                approval_id = f"approval-{turn_counter}"
                request = {
                    "method": "item/commandExecution/requestApproval",
                    "params": {"command": "true", "itemId": f"item-{turn_id}"},
                }
            else:
                request = json.loads(prompt.removeprefix("request:"))
                approval_id = request.pop("id", turn_counter)
            request["params"].setdefault("threadId", thread_id)
            request["params"].setdefault("turnId", turn_id)
            pending_approvals[approval_id] = (thread_id, turn_id, prompt)
            send({"id": approval_id, **request})
            if approval_id == "ordered":
                send({"method": "test/after-request", "params": {"threadId": thread_id}})
        else:
            emit_turn(thread_id, turn_id, prompt)
    elif method == "turn/steer":
        send({"id": request_id, "result": {"turnId": params["expectedTurnId"]}})
    elif method == "turn/interrupt":
        if params["threadId"] == "child":
            send({
                "method": "turn/completed",
                "params": {"threadId": "child", "turn": turn_record(params["turnId"], "interrupted")},
            })
        for approval_id, (thread_id, turn_id, _) in list(pending_approvals.items()):
            if turn_id == params["turnId"]:
                pending_approvals.pop(approval_id)
                send({
                    "method": "serverRequest/resolved",
                    "params": {"threadId": thread_id, "requestId": approval_id},
                })
                send({
                    "method": "turn/completed",
                    "params": {"threadId": thread_id, "turn": turn_record(turn_id, "interrupted")},
                })
        send({"id": request_id, "result": {}})
    elif method == "test/pause":
        time.sleep(params["seconds"])
        send({"id": request_id, "result": {}})
    elif method == "test/flood":
        time.sleep(0.3)
        send({"id": "flood-approval", "method": "item/fileChange/requestApproval", "params": {}})
        for index in range(20_000):
            send({"method": "warning", "params": {"message": f"flood-{index}-{'x' * 80}"}})
        send({"id": request_id, "result": {}})
    elif method == "test/garbage":
        time.sleep(0.3)
        print("not-json", flush=True)
        time.sleep(params["seconds"])
    else:
        send(
            {
                "id": request_id,
                "error": {
                    "code": -32601,
                    "message": f"unknown method: {method}",
                },
            }
        )
