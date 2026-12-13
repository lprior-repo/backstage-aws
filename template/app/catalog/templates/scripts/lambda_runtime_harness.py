#!/usr/bin/env python3
"""Runs a Lambda custom-runtime binary against a fake Runtime API.

Test harness only. Sends API Gateway HTTP API (payload v2) events built from
`METHOD PATH [JSON-BODY]` scenarios and asserts on status codes/bodies.

  lambda_runtime_harness.py ./target/debug/api scenarios.json
scenarios.json: [{"method":"PUT","path":"/items/a","body":{...},"status":200,"jsonpath":{"name":"x"}}]
"""
import json, os, subprocess, sys, threading, time, uuid
from http.server import BaseHTTPRequestHandler, HTTPServer

binary, scenario_file = sys.argv[1], sys.argv[2]
scenarios = json.load(open(scenario_file))
pending = list(scenarios)
results = []
current = {}
done = threading.Event()


def event(s):
    body = json.dumps(s["body"]) if "body" in s else ""
    return {
        "version": "2.0", "routeKey": "$default", "rawPath": s["path"], "rawQueryString": "",
        "headers": {"content-type": "application/json", "host": "x.execute-api.us-east-1.amazonaws.com"},
        "requestContext": {
            "accountId": "123456789012", "apiId": "x", "domainName": "x.execute-api.us-east-1.amazonaws.com",
            "domainPrefix": "x", "stage": "$default", "requestId": "r", "time": "01/Jan/2026:00:00:00 +0000",
            "timeEpoch": 0,
            "http": {"method": s["method"], "path": s["path"], "protocol": "HTTP/1.1", "sourceIp": "1.2.3.4", "userAgent": "t"},
        },
        "body": body, "isBase64Encoded": False,
    }


class Runtime(BaseHTTPRequestHandler):
    def log_message(self, *a): pass

    def do_GET(self):  # /next
        if not pending:
            done.set()
            self.send_response(200); self.send_header("Content-Length", "2"); self.end_headers(); self.wfile.write(b"{}")
            time.sleep(60); return
        s = pending.pop(0)
        current["s"] = s
        payload = json.dumps(event(s)).encode()
        self.send_response(200)
        for k, v in {"Lambda-Runtime-Aws-Request-Id": str(uuid.uuid4()), "Lambda-Runtime-Deadline-Ms": str(int(time.time() * 1000) + 30000),
                     "Lambda-Runtime-Invoked-Function-Arn": "arn:aws:lambda:us-east-1:123456789012:function:t",
                     "Content-Type": "application/json", "Content-Length": str(len(payload))}.items():
            self.send_header(k, v)
        self.end_headers(); self.wfile.write(payload)

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0)); data = self.rfile.read(n)
        if self.path.endswith("/response"):
            results.append((current["s"], json.loads(data)))
        elif self.path.endswith("/error"):
            results.append((current["s"], {"statusCode": 500, "body": data.decode(), "runtimeError": True}))
        self.send_response(202); self.send_header("Content-Length", "0"); self.end_headers()


server = HTTPServer(("127.0.0.1", 0), Runtime)
threading.Thread(target=server.serve_forever, daemon=True).start()
env = dict(os.environ, AWS_LAMBDA_RUNTIME_API=f"127.0.0.1:{server.server_port}",
           AWS_LAMBDA_FUNCTION_NAME="t", AWS_LAMBDA_FUNCTION_VERSION="1", AWS_LAMBDA_FUNCTION_MEMORY_SIZE="256",
           AWS_LAMBDA_LOG_GROUP_NAME="/aws/lambda/t", AWS_LAMBDA_LOG_STREAM_NAME="s", AWS_LAMBDA_LOG_FORMAT="JSON")
proc = subprocess.Popen([binary], env=env, stderr=subprocess.PIPE, text=True)
if not done.wait(60):
    proc.kill(); print("harness: timed out", file=sys.stderr); sys.exit(1)
proc.kill()

failed = 0
for s, r in results:
    ok = r.get("statusCode") == s["status"]
    body = {}
    if r.get("body"):
        try: body = json.loads(r["body"])
        except ValueError: body = {}
    for k, v in s.get("jsonpath", {}).items():
        ok = ok and body.get(k) == v
    print(("PASS" if ok else "FAIL"), s["method"], s["path"], r.get("statusCode"), r.get("body", "")[:100])
    failed += not ok
if len(results) != len(scenarios):
    print(f"FAIL: handled {len(results)} of {len(scenarios)} events"); failed += 1
sys.exit(1 if failed else 0)
