"""A stand-in for Azure, for scripts/gpui-azure.sh: Azure Resource Manager on one port, and a SQL
server behind a firewall on another. The SQL port refuses every login with error 40615 until the
firewall rule arrives, then passes connections on to a real SQL Server.

The check script sets Encrypt to Optional: only the login is encrypted then.

Usage: python tests/azure_stand_in.py ARM_PORT SQL_PORT REAL_HOST:PORT
"""
import http.server, json, re, socket, struct, sys, threading

ARM, SQL, REAL = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3].split(":")
IP = "203.0.113.7"
allowed = threading.Event()
SERVER = "/subscriptions/s1/resourceGroups/rg-data/providers/Microsoft.Sql/servers/standin"


class Arm(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def reply(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def refused(self):
        if self.headers.get("Authorization") != "Bearer stand-in":
            self.reply(401, {"error": {"code": "InvalidAuthenticationToken", "message": "bad token"}})
            return True

    def do_GET(self):
        path = self.path.split("?")[0]
        if path == "/rules":  # what the check script asks
            return self.reply(200, {"allowed": allowed.is_set()})
        if path == "/refuse":  # the rule stops applying
            allowed.clear()
            return self.reply(200, {})
        if path == "/apply":
            allowed.set()
            return self.reply(200, {})
        if self.refused():
            return
        if path == "/subscriptions":
            return self.reply(200, {"value": [
                {"subscriptionId": "s1", "displayName": "Contoso Dev", "tenantId": "contoso.example", "state": "Enabled"},
                {"subscriptionId": "s2", "displayName": "Locked", "state": "Enabled"}]})
        if path == "/subscriptions/s1/providers/Microsoft.Sql/servers":
            return self.reply(200, {"value": [{"id": SERVER, "name": "standin", "location": "westus3", "properties": {"fullyQualifiedDomainName": f"localhost,{SQL}"}}]})
        if path == f"{SERVER}/databases":
            return self.reply(200, {"value": [{"name": "master"}, {"name": "cobalt_test", "sku": {"tier": "GeneralPurpose"}, "properties": {"status": "Online"}}]})
        self.reply(403, {"error": {"code": "AuthorizationFailed", "message": "You can't read this subscription."}})

    def do_PUT(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
        if self.refused():
            return
        name = "Cobalt_" + IP.replace(".", "-")
        want = {"properties": {"startIpAddress": IP, "endIpAddress": IP}}
        if self.path.split("?")[0] != f"{SERVER}/firewallRules/{name}" or body != want:
            return self.reply(400, {"error": {"code": "BadRequest", "message": f"unexpected {self.path} {body}"}})
        allowed.set()
        self.reply(201, {"name": name})


def packet(kind, body):
    return struct.pack(">BBHHBB", kind, 1, len(body) + 8, 0, 1, 0) + body


def pipe(a, b, close=True):
    try:
        while data := a.recv(65536):
            b.sendall(data)
    except OSError:
        pass
    for s in (a, b) if close else ():
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def sql(s):
    try:
        if allowed.is_set():
            r = socket.create_connection((REAL[0], int(REAL[1])))
            threading.Thread(target=pipe, args=(r, s), daemon=True).start()
            return pipe(s, r)
        # The real server does the handshake (inside TDS packets). The login comes next, as a bare
        # TLS record, and is refused here, in the clear, as a server that encrypts only the login does
        r = socket.create_connection((REAL[0], int(REAL[1])))
        threading.Thread(target=pipe, args=(r, s, False), daemon=True).start()
        while (data := s.recv(65536)) and data[0] != 0x17:
            r.sendall(data)
        r.close()
        if not data:
            return
        text = (f"Cannot open server 'standin' requested by the login. Client with IP address '{IP}' is not allowed to access the server.  "
                "To enable access, use the Azure Management Portal or run sp_set_firewall_rule on the master database.")
        name = "standin"
        body = struct.pack("<IBB", 40615, 1, 14) + struct.pack("<H", len(text)) + text.encode("utf-16le")
        body += bytes([len(name)]) + name.encode("utf-16le") + bytes([0]) + struct.pack("<I", 1)
        done = bytes([0xFD]) + struct.pack("<HHQ", 2, 0, 0)
        s.sendall(packet(4, bytes([0xAA]) + struct.pack("<H", len(body)) + body + done))
        s.recv(1)
    except OSError:
        pass
    finally:
        s.close()


listener = socket.create_server(("127.0.0.1", SQL))
threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", ARM), Arm).serve_forever, daemon=True).start()
print("ready", flush=True)
while True:
    c, _ = listener.accept()
    threading.Thread(target=sql, args=(c,), daemon=True).start()
