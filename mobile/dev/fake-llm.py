#!/usr/bin/env python3
"""A canned OpenAI-compatible chat model for demoing the steward offline.

Every prompt gets the same reasoning, one query_entities call, and a short
Markdown reply, streamed at reading pace. Point domusd at it with
`--agent-base-url http://127.0.0.1:9401/v1 --agent-api-key x --agent-model demo`.
"""

import argparse
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

REASONING = "They want the living room's status. I'll query its entities, then summarise."
REPLY = (
    "Here's the **living room** right now:\n\n"
    "- **Lights** are declared, but their Lutron bridge isn't connected, so I can't read them.\n"
    "- **Grow Light Hours** is set to **5 h**.\n\n"
    "Want me to raise the grow lights to 8 hours for the winter?"
)
TITLE = "Living room status"


def chunk(delta: dict, finish: str | None = None) -> dict:
    return {
        "id": "fake",
        "object": "chat.completion.chunk",
        "created": int(time.time()),
        "model": "demo",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
    }


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt: str, *args: object) -> None:
        sys.stderr.write(f"{self.command} {self.path}\n")

    def do_POST(self) -> None:
        length = int(self.headers.get("content-length", 0))
        body = json.loads(self.rfile.read(length) or b"{}")
        if not self.path.endswith("/chat/completions"):
            self.send_response(404)
            self.end_headers()
            return
        if not body.get("stream"):
            self.reply_title()
            return
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        self.send(chunk({"role": "assistant", "content": ""}))
        if any(m.get("role") == "tool" for m in body.get("messages", [])):
            for word in REPLY.split(" "):
                self.send(chunk({"content": word + " "}), 0.06)
            self.send(chunk({}, "stop"))
        else:
            for word in REASONING.split(" "):
                self.send(chunk({"reasoning_content": word + " "}), 0.06)
            call = {"index": 0, "id": "call_1", "type": "function"}
            self.send(
                chunk(
                    {
                        "tool_calls": [
                            {
                                **call,
                                "function": {
                                    "name": "query_entities",
                                    "arguments": "",
                                },
                            }
                        ]
                    }
                )
            )
            arguments = json.dumps({"query": "living_room"})
            self.send(
                chunk(
                    {
                        "tool_calls": [
                            {"index": 0, "function": {"arguments": arguments}}
                        ]
                    }
                ),
                0.6,
            )
            self.send(chunk({}, "tool_calls"))
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def send(self, payload: dict, delay: float = 0.03) -> None:
        self.wfile.write(b"data: " + json.dumps(payload).encode() + b"\n\n")
        self.wfile.flush()
        time.sleep(delay)

    def reply_title(self) -> None:
        data = json.dumps(
            {
                "id": "fake",
                "object": "chat.completion",
                "created": int(time.time()),
                "model": "demo",
                "choices": [
                    {
                        "index": 0,
                        "finish_reason": "stop",
                        "message": {"role": "assistant", "content": TITLE},
                    }
                ],
                "usage": {
                    "prompt_tokens": 1,
                    "completion_tokens": 1,
                    "total_tokens": 2,
                },
            }
        ).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=9401)
    args = parser.parse_args()
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
