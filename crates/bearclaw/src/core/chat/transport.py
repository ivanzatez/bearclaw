"""One interactive stdio turn with either provider. Only public UI events are retained."""

import threading


def launch_options(agent, launcher, model, cwd, ask, native=None):
    """The command and Codex thread options for one turn. `native` is None for a throwaway
    turn (background reviews), "" to start a saved session, or the saved session to resume."""
    args = list(launcher)
    if agent == "claude":
        if ask:
            args = [a for a in args if a != "--dangerously-skip-permissions"]
            modes = [
                a.split("=", 1)[1] for a in args if a.startswith("--permission-mode=")
            ]
            if "--permission-mode" in args:
                modes += args[args.index("--permission-mode") + 1 :][:1]
            if not modes or modes[-1] not in ("manual", "plan", "dontAsk"):
                args += ["--permission-mode", "manual"]
        args += ["-p", "--verbose"]
        if native is None:
            args.append("--no-session-persistence")
        elif native:
            args += ["--resume", native]
        args += [
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
            "--permission-prompts",
            "host",
            "--permission-prompt-tool",
            "stdio",
        ]
        if model:
            args += ["--model", model]
        return args, {}
    options = {"cwd": str(cwd), "ephemeral": native is None}
    forwarded = [args[0]]
    i = 1
    while i < len(args):
        arg, sep, attached = args[i].partition("=")
        if arg == "--dangerously-bypass-approvals-and-sandbox":
            if not ask:
                options.update(sandbox="danger-full-access", approvalPolicy="never")
        elif arg in ("--sandbox", "-s", "--ask-for-approval", "-a", "--model", "-m"):
            if not sep:
                i += 1
                if i == len(args):
                    raise ValueError(f"Missing value for {arg}")
            key = (
                "sandbox"
                if arg in ("--sandbox", "-s")
                else "model"
                if arg in ("--model", "-m")
                else "approvalPolicy"
            )
            options[key] = attached if sep else args[i]
        else:
            forwarded.append(args[i])
        i += 1
    if ask:
        options.update(approvalPolicy="untrusted", approvalsReviewer="user")
        if options.get("sandbox") == "danger-full-access":
            options["sandbox"] = "workspace-write"
    if model:
        options["model"] = model
    return forwarded + ["app-server", "--listen", "stdio://"], options


class TurnStream:
    def __init__(self, proc, agent, prompt, options, resume=None, native=False):
        self.proc, self.agent, self.prompt, self.options = proc, agent, prompt, options
        # `native`: report the saved session as ("session", id). `resume`: the saved session
        # this turn continues; when the CLI cannot load it, `resume_failed` is set instead of
        # an error so the turn can start over from the history.
        self.resume, self.native = resume, native
        self.established = False
        self.resume_failed = False
        self.writer = threading.Lock()
        self.thread = None
        self.running_tools = {}
        self.stdin_closed = False

    def send(self, row):
        with self.writer:
            if self.stdin_closed:
                raise BrokenPipeError("The turn has ended")
            self.proc.stdin.write((dump(row) + "\n").encode())
            self.proc.stdin.flush()

    def finish_input(self):
        with self.writer:
            if not self.stdin_closed:
                self.stdin_closed = True
                self.proc.stdin.close()

    def start(self):
        if self.agent == "claude":
            self.send(
                {"type": "user", "message": {"role": "user", "content": self.prompt}}
            )
        else:
            self.send(
                {
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "clientInfo": {
                            "name": "bearclaw",
                            "title": "Bearclaw",
                            "version": "1",
                        },
                        "capabilities": {"experimentalApi": True},
                    },
                }
            )

    def decide(self, request, allow):
        rid, method, params = request
        if self.agent == "claude":
            choice = (
                {"behavior": "allow", "updatedInput": params.get("input", {})}
                if allow
                else {"behavior": "deny", "message": "Declined in Bearclaw"}
            )
            self.send(
                {
                    "type": "control_response",
                    "response": {
                        "subtype": "success",
                        "request_id": rid,
                        "response": choice,
                    },
                }
            )
        else:
            result = {"decision": "accept" if allow else "decline"}
            if method == "item/permissions/requestApproval":
                result = {
                    "permissions": params["permissions"] if allow else {},
                    "scope": "turn",
                }
            self.send({"id": rid, "result": result})

    def events(self, row):
        if self.agent == "claude":
            kind = row.get("type")
            if kind == "control_request":
                rid, params = row["request_id"], row["request"]
                if (
                    params.get("subtype") == "can_use_tool"
                    and params.get("tool_name") != "AskUserQuestion"
                ):
                    yield "approval", (rid, "tool", params)
                else:
                    self.send(
                        {
                            "type": "control_response",
                            "response": {
                                "subtype": "error",
                                "request_id": rid,
                                "error": "Unsupported host request",
                            },
                        }
                    )
            elif kind == "control_cancel_request":
                yield "withdraw", row.get("request_id")
            elif kind == "system" and row.get("subtype") == "init":
                self.established = True
                if self.native and row.get("session_id"):
                    yield "session", row["session_id"]
            elif kind == "result" and self.resume and not self.established:
                self.resume_failed = True
                self.finish_input()
            elif kind == "stream_event":
                event = row.get("event", {})
                block = event.get("content_block", {})
                delta = event.get("delta", {})
                if event.get("type") == "content_block_start":
                    if block.get("type") in ("thinking", "redacted_thinking"):
                        yield "phase", "Thinking"
                    elif block.get("type") == "tool_use":
                        yield "phase", "Running " + block.get("name", "tool")
                    elif block.get("type") == "text":
                        yield "phase", "Writing"
                if delta.get("type") == "text_delta":
                    yield "delta", delta.get("text", "")
            else:
                for event, value in output_events("claude", row):
                    if event == "tool" and kind == "assistant":
                        yield "phase", tool_title(value)
                    yield event, value
                if kind == "result":
                    self.finish_input()
            return
        method = row.get("method")
        p = row.get("params", {})
        if not method and "id" in row:
            if "error" in row:
                if row["id"] == 2 and self.resume:
                    self.resume_failed = True
                else:
                    yield "error", row["error"].get("message", "Codex request failed")
                self.finish_input()
            elif row["id"] == 1:
                self.send({"method": "initialized"})
                if self.resume:
                    params = {k: v for k, v in self.options.items() if k != "ephemeral"}
                    params["threadId"] = self.resume
                    self.send({"id": 2, "method": "thread/resume", "params": params})
                else:
                    self.send({"id": 2, "method": "thread/start", "params": self.options})
            elif row["id"] == 2:
                self.thread = row["result"]["thread"]["id"]
                self.established = True
                if self.native:
                    yield "session", self.thread
                self.send(
                    {
                        "id": 3,
                        "method": "turn/start",
                        "params": {
                            "threadId": self.thread,
                            "summary": "auto",
                            "input": [
                                {
                                    "type": "text",
                                    "text": self.prompt,
                                    "text_elements": [],
                                }
                            ],
                        },
                    }
                )
            return
        if "id" in row:
            if method in (
                "item/commandExecution/requestApproval",
                "item/fileChange/requestApproval",
                "item/permissions/requestApproval",
            ):
                details = dict(p)
                item = self.running_tools.get(p.get("itemId"))
                if item:
                    details["toolAction"] = item
                yield "approval", (row["id"], method, details)
            else:
                self.send(
                    {
                        "id": row["id"],
                        "error": {
                            "code": -32601,
                            "message": "Unsupported Bearclaw host request",
                        },
                    }
                )
                yield "error", f"Unsupported Codex request: {method}"
            return
        if method == "serverRequest/resolved":
            yield "withdraw", p.get("requestId")
        elif method == "item/commandExecution/outputDelta":
            lines = p.get("delta", "").strip().splitlines()
            if lines:
                yield "phase", "Output  " + lines[-1][:300]
        elif method == "item/agentMessage/delta":
            yield "delta", p["delta"]
        elif method == "item/reasoning/summaryTextDelta":
            yield "summary_delta", p["delta"]
        elif method in ("item/started", "item/completed"):
            item = p["item"]
            kind = item["type"]
            if kind == "reasoning":
                if method == "item/started":
                    yield "phase", "Thinking"
                elif item.get("summary"):
                    yield "summary", "\n".join(item["summary"])
            elif kind == "agentMessage":
                if method == "item/started":
                    yield "phase", "Writing"
                elif item.get("text"):
                    yield "assistant", item["text"]
            elif kind in (
                "commandExecution",
                "fileChange",
                "mcpToolCall",
                "dynamicToolCall",
                "webSearch",
                "functionCallOutput",
                "plan",
            ):
                if method == "item/started":
                    self.running_tools[item["id"]] = item
                    yield "phase", tool_title(dump(item))
                else:
                    self.running_tools.pop(item["id"], None)
                    yield "tool", dump(item)
        elif method == "turn/completed":
            turn = p["turn"]
            if turn.get("status") == "completed":
                yield "final", ""
            else:
                yield (
                    "error",
                    (turn.get("error") or {}).get("message")
                    or turn.get("status", "Turn ended"),
                )
            self.finish_input()
