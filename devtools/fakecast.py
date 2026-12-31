"""The part of Icecast that live.py needs, for tests without the real one. Port 18000, password local-test."""
import base64
import queue
import socketserver
import threading
import time
import urllib.parse
from xml.sax.saxutils import escape

MOUNTS = {"/radio": "/dj"}  # the relay listeners use
sources, lock = {}, threading.Lock()


class Handler(socketserver.StreamRequestHandler):
    def reply(self, status, body=b"", kind="text/plain"):
        self.wfile.write(f"HTTP/1.0 {status}\r\nContent-Type: {kind}\r\n\r\n".encode() + body)

    def handle(self):
        method, target, _ = self.rfile.readline().decode().split(" ", 2)
        head = {}
        while line := self.rfile.readline().decode("utf-8").strip():
            name, value = line.split(":", 1)
            head[name.lower()] = value.strip()
        path, _, query = target.partition("?")
        query = dict(urllib.parse.parse_qsl(query))
        if method == "PUT" or path == "/admin/metadata":
            if head.get("authorization") != "Basic " + base64.b64encode(b"source:local-test").decode():
                return self.reply("401 Unauthorized")
        if method == "PUT":
            with lock:
                if path in sources:
                    return self.reply("403 Forbidden", b"Mountpoint in use")
                source = sources[path] = dict(head=head, title="", start=b"", listeners=[])
            try:
                self.wfile.write(b"HTTP/1.1 100 Continue\r\n\r\n")
                start = b""
                while data := self.rfile.read1(4096):
                    # An Ogg stream makes no sense without its first two pages.
                    if len(start) < 8192:
                        start += data
                        pages = start.split(b"OggS")
                        if start.startswith(b"OggS") and len(pages) > 3:
                            source["start"] = b"OggS".join(pages[:3])
                    for listener in source["listeners"]:
                        listener.put(data)
            except OSError:
                pass
            finally:
                with lock:
                    del sources[path]
                for listener in source["listeners"]:
                    listener.put(None)
        elif path == "/admin/metadata":
            source = sources.get(query["mount"])
            if query.get("mode") != "updinfo" or not source:
                return self.reply("400 Bad request", b"mount or command unknown")
            source["title"] = query["song"]
            self.reply("200 OK", b"<iceresponse><return>1</return></iceresponse>")
        elif path == "/admin/stats":
            xml = "".join(f"<source mount='{m}'><server_name>{escape(s['head']['ice-name'])}</server_name><server_description>"
                          f"{escape(s['head']['ice-description'])}</server_description><title>{escape(s['title'])}</title></source>"
                          for m, s in list(sources.items()))
            self.reply("200 OK", f"<icestats>{xml}</icestats>".encode(), "text/xml")
        elif path == "/status-json.xsl":
            rows = "".join('{"listeners":%d,"listenurl":"http://localhost:18000%s",},' % (len(sources[MOUNTS.get(m, m)]["listeners"]), m)
                           for m in [*sources, *MOUNTS] if MOUNTS.get(m, m) in sources)
            self.reply("200 OK", ('{"icestats":{"source":[' + rows + "]}}").encode())
        elif source := sources.get(MOUNTS.get(path, path)):
            self.reply("200 OK", kind=source["head"]["content-type"])
            while not source["start"] and "ogg" in source["head"]["content-type"]:
                time.sleep(.02)
            mine = queue.Queue()
            if source["start"]:
                mine.put(source["start"])
            source["listeners"].append(mine)
            try:
                while data := mine.get():
                    self.wfile.write(data)
            except OSError:
                pass
            finally:
                source["listeners"].remove(mine)
        else:
            self.reply("404 Not Found")


def start():
    socketserver.ThreadingTCPServer.daemon_threads = True
    server = socketserver.ThreadingTCPServer(("127.0.0.1", 18000), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


if __name__ == "__main__":
    start()
    threading.Event().wait()
