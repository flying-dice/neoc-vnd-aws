"""The loopback service of the aws bench: a DynamoDB-shaped JSON endpoint that checks SigV4.

Listens on 127.0.0.1 on a port of its choosing (printed on the first line of stdout) and answers

  POST /  with x-amz-target DynamoDB_20120810.GetItem  one item
  POST /  with x-amz-target DynamoDB_20120810.Scan     a page of SCAN_ITEMS items (about a mebibyte)
  GET  /quit                                           ends the server

but only to a request whose Authorization header is the valid SigV4 signature for the public example credentials (the
AWS documentation's, below): anything else is a 403, so a side that signs wrongly cannot be benched. It ends by itself
60 s after its last request. Standard library only; nothing leaves the loopback interface.
"""
import hashlib
import hmac
import json
import os
import socket
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ACCESS_KEY = "AKIDEXAMPLE"
SECRET_KEY = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY"
SCAN_ITEMS = 4000

ITEM = json.dumps({"Item": {"id": {"S": "one"}, "n": {"N": "42"}, "name": {"S": "the only one"}}}, separators=(",", ":")).encode()
SCAN = json.dumps(
    {
        "Count": SCAN_ITEMS,
        "ScannedCount": SCAN_ITEMS,
        "Items": [
            {"id": {"S": f"item-{i}"}, "n": {"N": str(i)}, "name": {"S": f"Item number {i}"}, "tags": {"L": [{"S": "a"}, {"S": "b"}]}}
            for i in range(1, SCAN_ITEMS + 1)
        ],
    },
    separators=(",", ":"),
).encode()

last_request = time.monotonic()


def hmac_sha256(key: bytes, data: str) -> bytes:
    return hmac.new(key, data.encode(), hashlib.sha256).digest()


def valid(headers, body: bytes) -> bool:
    """Whether the Authorization header is the SigV4 signature of this root-path POST."""
    auth = headers.get("authorization", "")
    prefix = "AWS4-HMAC-SHA256 Credential="
    if not auth.startswith(prefix):
        return False
    try:
        credential, rest = auth[len(prefix):].split(", SignedHeaders=", 1)
        signed, signature = rest.split(", Signature=", 1)
        access, date, region, service, terminator = credential.split("/")
    except ValueError:
        return False
    if access != ACCESS_KEY or terminator != "aws4_request":
        return False
    stamp = headers.get("x-amz-date", "")
    if not stamp.startswith(date):
        return False
    names = signed.split(";")
    if "host" not in names:
        return False
    canonical_headers = "".join(f"{name}:{headers.get(name, '').strip()}\n" for name in names)
    canonical = "\n".join(["POST", "/", "", canonical_headers, signed, hashlib.sha256(body).hexdigest()])
    to_sign = "\n".join(
        ["AWS4-HMAC-SHA256", stamp, f"{date}/{region}/{service}/aws4_request", hashlib.sha256(canonical.encode()).hexdigest()]
    )
    key = ("AWS4" + SECRET_KEY).encode()
    for part in (date, region, service, "aws4_request"):
        key = hmac_sha256(key, part)
    return hmac.compare_digest(hmac_sha256(key, to_sign).hex(), signature)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def setup(self):
        super().setup()
        # like any real server: no Nagle delay on a response
        self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)

    def log_message(self, *args):
        pass

    def reply(self, status: int, body: bytes, content_type: str = "application/x-amz-json-1.0"):
        # the head and the body leave in one write, as a real server sends them
        head = f"HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {len(body)}\r\n\r\n"
        self.wfile.write(head.encode() + body)

    def do_GET(self):
        global last_request
        last_request = time.monotonic()
        if self.path == "/quit":
            self.reply(200, b"bye", "text/plain")
            os._exit(0)
        self.reply(404, b"not found", "text/plain")

    def do_POST(self):
        global last_request
        last_request = time.monotonic()
        body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        headers = {name.lower(): value for name, value in self.headers.items()}
        if self.path != "/" or not valid(headers, body):
            self.reply(403, b'{"__type":"InvalidSignatureException","message":"bad signature"}')
            return
        target = headers.get("x-amz-target", "")
        if target == "DynamoDB_20120810.GetItem":
            self.reply(200, ITEM)
        elif target == "DynamoDB_20120810.Scan":
            self.reply(200, SCAN)
        else:
            self.reply(400, b'{"__type":"UnknownOperationException"}')


def watchdog():
    while True:
        time.sleep(1)
        if time.monotonic() - last_request > 60:
            os._exit(0)


server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
server.daemon_threads = True
print(server.server_address[1], flush=True)
threading.Thread(target=watchdog, daemon=True).start()
server.serve_forever()
