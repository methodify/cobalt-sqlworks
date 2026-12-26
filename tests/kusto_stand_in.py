"""A stand-in for a Kusto cluster, for scripts/gpui-kusto.sh. It knows a few queries by their text.

Usage: python tests/kusto_stand_in.py PORT
       python tests/kusto_stand_in.py PORT CLUSTER TOKEN_FILE

The second form passes requests on to a real cluster with the token from the file, so that a test
copy of Cobalt can use one without signing in. It listens on this computer only.
"""
import http.server, json, re, sys, threading, time, urllib.error, urllib.request

PORT = int(sys.argv[1])
REAL = sys.argv[2:4]
DB = "Sales data"
seen, stopped = [], set()

COLUMNS = {"orders": [("id", "long"), ("placed at", "datetime"), ("amount", "decimal"), ("props", "dynamic")], "people": [("name", "string"), ("age", "int")]}


def fields(cols):
    return [{"Name": n, "CslType": t} for n, t in cols]


SCHEMA = {"Databases": {DB: {"Name": DB,
    "Tables": {t: {"Name": t, "OrderedColumns": fields(c)} for t, c in COLUMNS.items()},
    "MaterializedViews": {"latest": {"Name": "latest", "OrderedColumns": fields(COLUMNS["orders"])}},
    "ExternalTables": {"archive": {"Name": "archive", "OrderedColumns": fields(COLUMNS["people"])}},
    "Functions": {"older_than": {"Name": "older_than", "InputParameters": fields([("years", "int")]), "Body": "{ people | where age > years }"}}}}}


def v1(cols, rows):
    return {"Tables": [{"TableName": "Table_0", "Columns": [{"ColumnName": c, "ColumnType": t} for c, t in cols], "Rows": rows}]}


def rows_of(csl):
    """Columns, how many rows, and the row for a number."""
    if "people" in csl:
        return COLUMNS["people"], 2, lambda i: [["Ada", 36], ["Grace", None]][i]
    if "sales" in csl:  # not in the schema: a day, a region, and a number
        return [("day", "datetime"), ("region", "string"), ("n", "long")], 4, lambda i: [f"2026-12-{24 + i // 2}T00:00:00Z", ["east", "west"][i % 2], i + 1]
    n = int((re.search(r"take (\d+)", csl) or [0, 3])[1])
    return COLUMNS["orders"], n, lambda i: [9007199254740993 + i, "2026-12-24T12:34:56.1234567Z", "12.3400", {"note": f"n{i}", "tags": ["a", None]}]


class Cluster(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def reply(self, status, body):
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):  # what the check script asks
        self.reply(200, {"seen": seen, "stopped": sorted(stopped)})

    def line(self, text):
        data = (text + "\n").encode()
        self.wfile.write(b"%x\r\n%s\r\n" % (len(data), data))
        self.wfile.flush()

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if REAL:
            return self.pass_on(body)
        q = json.loads(body)
        csl, options = q["csl"], q.get("properties", {}).get("Options", {})
        seen.append({"csl": csl, "db": q.get("db"), "read_only": bool(options.get("request_readonly"))})
        if self.path == "/v1/rest/mgmt":
            return self.mgmt(csl)
        if "missing" in csl:
            return self.reply(400, {"error": {"code": "General_BadRequest", "message": "Request is invalid and cannot be executed.", "@message": "Semantic error: 'missing' isn't a table [line:position=2:3]"}})
        self.send_response(200)
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        cols, n, row = rows_of(csl)
        self.line('[{"FrameType":"DataSetHeader","IsProgressive":false,"Version":"v2.0","IsFragmented":true}')
        self.line("," + json.dumps({"FrameType": "TableHeader", "TableId": 1, "TableKind": "PrimaryResult", "TableName": "PrimaryResult", "Columns": [{"ColumnName": c, "ColumnType": t} for c, t in cols]}))
        for at in range(0, n, 1000):
            self.line("," + json.dumps({"FrameType": "TableFragment", "TableFragmentType": "DataAppend", "TableId": 1, "Rows": [row(i) for i in range(at, min(n, at + 1000))]}))
        if "forever" in csl:
            for _ in range(300):
                if self.headers["x-ms-client-request-id"] in stopped:
                    break
                time.sleep(0.1)
        self.line(',{"FrameType":"TableCompletion","TableId":1,"RowCount":%d}' % n)
        self.line(',{"FrameType":"DataSetCompletion","HasErrors":false,"Cancelled":false}')
        self.line("]")
        self.wfile.write(b"0\r\n\r\n")

    def mgmt(self, csl):
        text = lambda *names: [(n, "string") for n in names]
        if csl == ".show databases":
            return self.reply(200, v1(text("DatabaseName", "PrettyName", "DatabaseAccessMode"), [[DB, "", "ReadWrite"], ["Spare", "", "ReadWrite"]]))
        if csl == ".show version":
            return self.reply(200, v1(text("BuildVersion", "ServiceOffering"), [["1.0.1", '{"Type":"Azure Data Explorer"}']]))
        if csl.endswith("schema as json"):
            return self.reply(200, v1(text("DatabaseSchema"), [[json.dumps(SCHEMA if DB in csl else {"Databases": {"Spare": {}}})]]))
        if csl.startswith(".cancel query"):
            stopped.add(re.search(r"Cobalt\.Query;[0-9a-f-]+", csl)[0])
            return self.reply(200, v1([], []))
        if csl.startswith(".show tables"):
            return self.reply(200, v1(text("TableName"), [[t] for t in COLUMNS]))
        if csl.startswith(".ingest"):
            return self.reply(200, v1(text("ExtentId"), [["e"]]))
        if csl.startswith(".create"):
            return self.reply(200, v1(text("TableName"), [["made"]]))
        self.reply(400, {"error": {"code": "BadRequest", "message": "no", "@message": "Syntax error: A recognition error occurred."}})

    def pass_on(self, body):
        with open(REAL[1]) as f:
            token = f.read().strip()
        head = {k: v for k, v in self.headers.items() if k.lower() in ("content-type", "accept", "x-ms-client-request-id", "x-ms-app")}
        req = urllib.request.Request(REAL[0].rstrip("/") + self.path, body, {**head, "Authorization": "Bearer " + token})
        try:
            r = urllib.request.urlopen(req)
        except urllib.error.HTTPError as e:
            return self.reply(e.code, e.read())
        self.send_response(200)
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        while data := r.read1(65536):
            self.wfile.write(b"%x\r\n%s\r\n" % (len(data), data))
        self.wfile.write(b"0\r\n\r\n")


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, address):  # a cancelled query closes its connection
        if not isinstance(sys.exc_info()[1], ConnectionError):
            super().handle_error(request, address)


Server(("127.0.0.1", PORT), Cluster).serve_forever()
