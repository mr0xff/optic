#!/usr/bin/env python3
"""Microsoft Graph simulada para os testes do OneDrive do Optic (tarefa 1.4).

Serve uma pasta local como se fosse uma unidade do OneDrive pessoal, com o
comportamento medido na conta real (docs/onedrive.md, tarefa 1.6):

- itens por caminho (`/me/drive/root:/a/b.jpg:`) e por ID (o inode, por isso
  um ficheiro renomeado por fora, por exemplo pelo WebDAV, mantém o ID);
- eTag e cTag: o cTag muda só quando o conteúdo muda; o eTag muda também com
  o nome e continua a mudar sozinho durante `ETAG_DRIFT` segundos depois de
  cada alteração, como o OneDrive enquanto processa uma foto;
- `PUT …/content` e sessões de envio com `If-Match` (eTag ou cTag) → 412, e
  `@microsoft.graph.conflictBehavior=fail` → 409;
- `/delta` com `deltaLink` (instantâneos em memória; um token desconhecido dá
  410 `resyncRequired`, como depois de um reinício do servidor);
- miniaturas small/medium/large com URLs sem autenticação, e `$batch` (≤ 20);
- token falso obrigatório (401 sem ele) e falhas injetáveis (`POST /_mock/faults`).

Só usa a biblioteca padrão: corre no contentor (compose.yaml) ou diretamente,
`python3 graph_mock.py --root <pasta> --port 8181`.
"""

import argparse
import base64
import email.utils
import json
import mimetypes
import os
import re
import secrets
import shutil
import struct
import threading
import time
import urllib.parse
import zlib
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

API = "/v1.0"
THUMB_SIZES = {"small": 96, "medium": 176, "large": 800}
IMAGE_EXT = {".jpg", ".jpeg", ".png", ".webp", ".gif", ".tif", ".tiff", ".bmp"}
MAX_BATCH = 20
ITEM_REF = re.compile(r"(root|items/[^/:]+)(?::(/[^:]*):?)?(?:/(children|content|delta|thumbnails|createUploadSession)(?:\(\))?)?/?")


class GraphError(Exception):
    def __init__(self, status, code, message, headers=None):
        super().__init__(message)
        self.status, self.code, self.message, self.headers = status, code, message, headers or {}


def not_found():
    return GraphError(404, "itemNotFound", "The resource could not be found.")


def iso(ts):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(ts))


def image_size(path):
    """(largura, altura) de um JPEG ou PNG a partir do cabeçalho, ou None."""
    try:
        with open(path, "rb") as f:
            return image_size_bytes(f.read(64 * 1024))
    except OSError:
        return None


def image_size_bytes(head):
    """(largura, altura) a partir dos primeiros bytes de um JPEG ou PNG, ou None."""
    if head.startswith(b"\x89PNG\r\n\x1a\n") and len(head) >= 24:
        return struct.unpack(">II", head[16:24])
    if head.startswith(b"\xff\xd8"):
        i = 2
        while i + 9 < len(head):
            if head[i] != 0xFF:
                i += 1
                continue
            marker = head[i + 1]
            if marker in (0xD8, 0x01) or 0xD0 <= marker <= 0xD7:
                i += 2
                continue
            length = struct.unpack(">H", head[i + 2 : i + 4])[0]
            if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                h, w = struct.unpack(">HH", head[i + 5 : i + 9])
                return w, h
            i += 2 + length
    return None


def gray_png(w, h):
    """PNG cinzento de w×h, para as miniaturas (sem bibliotecas de imagem)."""

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    raw = (b"\x00" + b"\x80" * w) * h
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 0, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 6))
        + chunk(b"IEND", b"")
    )


class Drive:
    """Estado da unidade: versões de eTag/cTag por inode, instantâneos da delta e sessões de envio."""

    def __init__(self, root, etag_drift, drift_step):
        self.root = os.path.realpath(root)
        self.etag_drift = etag_drift
        self.drift_step = drift_step
        self.lock = threading.RLock()
        self.versions = {}  # inode → {"sig", "path", "c", "e", "changed"}
        self.snapshots = {}  # token → (id da pasta, {id: eTag})
        self.sessions = {}  # id → {"path", "size", "data", "conflict", "if_match", "expires"}
        self.faults = []  # [{"status", "code", "retry_after", "count", "match"}]
        self.drive_id = secrets.token_hex(8).upper()

    # Caminhos e IDs

    def fs_path(self, rel):
        rel = urllib.parse.unquote(rel).strip("/")
        full = os.path.realpath(os.path.join(self.root, rel))
        if full != self.root and not full.startswith(self.root + os.sep):
            raise GraphError(400, "invalidRequest", "Path escapes the drive root.")
        return full

    def rel(self, full):
        r = os.path.relpath(full, self.root)
        return "" if r == "." else r.replace(os.sep, "/")

    def item_id(self, full):
        ino = os.stat(full).st_ino
        return f"{ino:X}!{self.drive_id[:4]}"

    def by_id(self, item_id):
        try:
            ino = int(item_id.split("!")[0], 16)
        except ValueError:
            raise not_found()
        if os.stat(self.root).st_ino == ino:
            return self.root
        for dirpath, dirnames, filenames in os.walk(self.root):
            for name in dirnames + filenames:
                full = os.path.join(dirpath, name)
                try:
                    if os.lstat(full).st_ino == ino:
                        return full
                except FileNotFoundError:
                    continue
        raise not_found()

    # Versões

    def touch(self, full, content_changed):
        """Regista uma alteração feita por este servidor (envio, criação)."""
        with self.lock:
            st = os.stat(full)
            v = self.versions.get(st.st_ino)
            now = time.time()
            if v is None:
                self.versions[st.st_ino] = {"sig": (st.st_size, st.st_mtime_ns), "path": full, "c": 1, "e": 1, "changed": now}
                return
            if content_changed:
                v["c"] += 1
            v["e"] = self.current_e(v, now) + 1
            v["sig"], v["path"], v["changed"] = (st.st_size, st.st_mtime_ns), full, now

    def current_e(self, v, now):
        steps = int(min(now - v["changed"], self.etag_drift) // self.drift_step) if self.drift_step > 0 else 0
        return v["e"] + steps

    def tags(self, full, st):
        """(eTag, cTag) atuais; deteta também mudanças feitas por fora (WebDAV)."""
        with self.lock:
            now = time.time()
            sig = (st.st_size, st.st_mtime_ns)
            v = self.versions.get(st.st_ino)
            if v is None:
                v = self.versions[st.st_ino] = {"sig": sig, "path": full, "c": 1, "e": 1, "changed": now - self.etag_drift}
            elif v["sig"] != sig or v["path"] != full:
                if v["sig"] != sig and not os.path.isdir(full):
                    v["c"] += 1
                v["e"] = self.current_e(v, now) + 1
                v["sig"], v["path"], v["changed"] = sig, full, now
            guid = f"{st.st_ino:08X}-0000-4000-8000-{self.drive_id[:12]:0>12}"
            return f'"{{{guid}}},{self.current_e(v, now)}"', f'"c:{{{guid}}},{v["c"]}"'

    # Representação JSON

    def item(self, full, base):
        if not os.path.exists(full):
            raise not_found()
        st = os.stat(full)
        etag, ctag = self.tags(full, st)
        rel = self.rel(full)
        out = {
            "id": self.item_id(full),
            "name": os.path.basename(full) if rel else "root",
            "eTag": etag,
            "cTag": ctag,
            "size": st.st_size,
            "createdDateTime": iso(st.st_mtime),
            "lastModifiedDateTime": iso(st.st_mtime),
            "fileSystemInfo": {"createdDateTime": iso(st.st_mtime), "lastModifiedDateTime": iso(st.st_mtime)},
            "parentReference": {"driveId": self.drive_id, "driveType": "personal"},
        }
        if rel:
            parent = os.path.dirname(full)
            prel = self.rel(parent)
            out["parentReference"].update({"id": self.item_id(parent), "path": "/drive/root:" + ("/" + prel if prel else "")})
        else:
            out["root"] = {}
        if os.path.isdir(full):
            out["folder"] = {"childCount": len(os.listdir(full))}
            out["size"] = sum(os.path.getsize(os.path.join(d, f)) for d, _, fs in os.walk(full) for f in fs)
        else:
            mime = mimetypes.guess_type(full)[0] or "application/octet-stream"
            out["file"] = {"mimeType": mime}
            out["@microsoft.graph.downloadUrl"] = f"{base}/_download/{out['id']}?k={secrets.token_hex(4)}"
            dims = image_size(full)
            if dims:
                out["image"] = {"width": dims[0], "height": dims[1]}
        return out

    def check_if_match(self, full, header):
        if not header or header.strip() == "*":
            return
        etag, ctag = self.tags(full, os.stat(full))
        if header.strip() not in (etag, ctag):
            raise GraphError(412, "notAllowed", "ETag does not match current item's value")

    # Escritas

    def write(self, full, data, conflict, if_match):
        exists = os.path.exists(full)
        if exists and os.path.isdir(full):
            raise GraphError(409, "nameAlreadyExists", "The specified item name already exists.")
        if exists:
            if conflict == "fail":
                raise GraphError(409, "nameAlreadyExists", "The specified item name already exists.")
            if conflict == "rename":
                full = self.free_name(full)
                exists = False
            else:
                self.check_if_match(full, if_match)
        elif if_match and if_match.strip() != "*":
            raise GraphError(412, "notAllowed", "ETag does not match current item's value")
        os.makedirs(os.path.dirname(full), exist_ok=True)
        tmp = os.path.join(os.path.dirname(full), f".graph-mock-{secrets.token_hex(4)}")
        with open(tmp, "wb") as f:
            f.write(data)
        if exists:
            os.chmod(tmp, os.stat(full).st_mode & 0o7777)
            # mesmo inode que o original, para o ID não mudar (como no OneDrive)
            with open(full, "r+b") as dst, open(tmp, "rb") as src:
                dst.truncate(0)
                shutil.copyfileobj(src, dst)
            os.unlink(tmp)
        else:
            os.rename(tmp, full)
        self.touch(full, content_changed=True)
        return full, not exists

    @staticmethod
    def free_name(full):
        stem, ext = os.path.splitext(full)
        n = 1
        while os.path.exists(f"{stem} {n}{ext}"):
            n += 1
        return f"{stem} {n}{ext}"

    # Delta

    def scan(self, folder):
        out = {}
        for dirpath, dirnames, filenames in os.walk(folder):
            dirnames[:] = [d for d in dirnames if not d.startswith(".graph-mock-")]
            for name in [None] + dirnames + filenames:
                if name and name.startswith(".graph-mock-"):
                    continue
                full = dirpath if name is None else os.path.join(dirpath, name)
                if name is None and dirpath != folder:
                    continue
                try:
                    out[self.item_id(full)] = (self.tags(full, os.stat(full))[0], full)
                except FileNotFoundError:
                    continue
        return out

    def delta(self, folder, token, base):
        with self.lock:
            now = self.scan(folder)
            if token is None:
                changed = list(now.values())
                deleted = []
            else:
                snap = self.snapshots.get(token)
                if snap is None or snap[0] != self.item_id(folder):
                    raise GraphError(410, "resyncRequired", "The delta token is no longer valid; resync from the start.")
                before = snap[1]
                changed = [v for k, v in now.items() if k not in before or before[k][0] != v[0]]
                deleted = [(k, before[k][1]) for k in before if k not in now]
                # como no OneDrive, as pastas-mãe de um item alterado também vêm na resposta
                parents = {}
                for _, full in changed + [(None, p) for _, p in deleted]:
                    p = os.path.dirname(full)
                    while p.startswith(folder) and len(p) >= len(folder):
                        if os.path.isdir(p):
                            parents[self.item_id(p)] = (now.get(self.item_id(p), (None, p))[0], p)
                        if p == folder:
                            break
                        p = os.path.dirname(p)
                seen = {self.item_id(f) for _, f in changed if os.path.exists(f)}
                changed = [v for k, v in parents.items() if k not in seen] + changed
            items = [self.item(full, base) for _, full in sorted(changed, key=lambda v: v[1]) if os.path.exists(full)]
            for k, full in deleted:
                items.append({"id": k, "name": os.path.basename(full), "deleted": {"state": "deleted"}})
            new = secrets.token_urlsafe(12)
            self.snapshots[new] = (self.item_id(folder), {k: (v[0], v[1]) for k, v in now.items()})
            return items, new


class Handler(BaseHTTPRequestHandler):
    server_version = "OpticGraphMock/1"
    protocol_version = "HTTP/1.1"

    # Utilitários

    @property
    def drive(self):
        return self.server.drive

    def base(self):
        return f"http://{self.headers.get('Host', 'localhost')}{API}"

    def send_json(self, status, body, headers=None):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def send_bytes(self, status, data, ctype):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        """Corpo do pedido, lido uma só vez (a ligação é reutilizada entre pedidos)."""
        if self._body is None:
            n = int(self.headers.get("Content-Length") or 0)
            self._body = self.rfile.read(n) if n else b""
        return self._body

    def log_message(self, fmt, *args):
        if not self.server.quiet:
            super().log_message(fmt, *args)

    def handle_any(self, method):
        self._body = None
        try:
            url = urllib.parse.urlsplit(self.path)
            query = dict(urllib.parse.parse_qsl(url.query, keep_blank_values=True))
            if self.server.latency:
                time.sleep(self.server.latency)
            if url.path.startswith("/_mock/"):
                return self.control(method, url.path, query)
            if url.path.startswith("/_download/") or url.path.startswith("/_thumb/") or url.path.startswith("/_upload/"):
                self.inject_fault(url.path)
                return self.public(method, url.path, query)
            if not url.path.startswith(API + "/"):
                raise not_found()
            if self.headers.get("Authorization") != f"Bearer {self.server.token}":
                raise GraphError(401, "InvalidAuthenticationToken", "Access token is empty or invalid.")
            self.inject_fault(url.path)
            status, body, headers = self.route(method, url.path[len(API) :], query, self.body(), dict(self.headers))
            if isinstance(body, bytes):
                self.send_bytes(status, body, headers.pop("Content-Type", "application/octet-stream"))
            elif body is None:
                self.send_response(status)
                for k, v in headers.items():
                    self.send_header(k, v)
                self.send_header("Content-Length", "0")
                self.end_headers()
            else:
                self.send_json(status, body, headers)
        except GraphError as e:
            self.body()
            self.send_json(e.status, {"error": {"code": e.code, "message": e.message}}, e.headers)
        except (FileNotFoundError, NotADirectoryError):
            self.body()
            self.send_json(404, {"error": {"code": "itemNotFound", "message": "The resource could not be found."}})
        except Exception as e:  # erro do simulador: responder em vez de deixar a ligação pendurada
            self.body()
            self.send_json(500, {"error": {"code": "generalException", "message": f"graph_mock: {e!r}"}})

    do_GET = lambda self: self.handle_any("GET")  # noqa: E731
    do_PUT = lambda self: self.handle_any("PUT")  # noqa: E731
    do_POST = lambda self: self.handle_any("POST")  # noqa: E731
    do_DELETE = lambda self: self.handle_any("DELETE")  # noqa: E731
    do_PATCH = lambda self: self.handle_any("PATCH")  # noqa: E731

    def inject_fault(self, path):
        with self.drive.lock:
            for f in self.drive.faults:
                if f["count"] > 0 and f.get("match", "") in path:
                    f["count"] -= 1
                    headers = {"Retry-After": str(f["retry_after"])} if f.get("retry_after") is not None else {}
                    raise GraphError(f["status"], f.get("code", "serviceNotAvailable"), "Injected by graph_mock.", headers)

    # Controlo do simulador

    def control(self, method, path, query):
        d = self.drive
        if path == "/_mock/faults" and method == "POST":
            spec = json.loads(self.body() or b"{}")
            spec.setdefault("count", 1)
            with d.lock:
                d.faults.append(spec)
            return self.send_json(200, {"faults": d.faults})
        if path == "/_mock/reset" and method == "POST":
            self.body()
            with d.lock:
                d.faults.clear()
                d.snapshots.clear()
                d.sessions.clear()
            return self.send_json(200, {"ok": True})
        if path == "/_mock/health":
            return self.send_json(200, {"ok": True, "root": d.root})
        raise not_found()

    # URLs sem autenticação (como os pré-assinados do OneDrive)

    def public(self, method, path, query):
        d = self.drive
        parts = path.strip("/").split("/")
        if parts[0] == "_download" and method == "GET":
            full = d.by_id(parts[1])
            with open(full, "rb") as f:
                return self.send_bytes(200, f.read(), mimetypes.guess_type(full)[0] or "application/octet-stream")
        if parts[0] == "_thumb" and method == "GET":
            full = d.by_id(parts[1])
            w, h = self.thumb_dims(full, THUMB_SIZES[parts[2]])
            return self.send_bytes(200, gray_png(w, h), "image/png")
        if parts[0] == "_upload" and method == "PUT":
            return self.upload_chunk(parts[1])
        if parts[0] == "_upload" and method == "DELETE":
            with d.lock:
                d.sessions.pop(parts[1], None)
            self.send_response(204)
            self.send_header("Content-Length", "0")
            return self.end_headers()
        raise not_found()

    @staticmethod
    def thumb_dims(full, box):
        dims = image_size(full) or (box, box)
        scale = min(box / dims[0], box / dims[1], 1.0)
        return max(1, round(dims[0] * scale)), max(1, round(dims[1] * scale))

    def upload_chunk(self, sid):
        d = self.drive
        with d.lock:
            s = d.sessions.get(sid)
        if s is None or s["expires"] < time.time():
            raise GraphError(404, "itemNotFound", "The upload session was not found.")
        rng = self.headers.get("Content-Range", "")
        data = self.body()
        try:
            unit, spec = rng.split(" ")
            span, total = spec.split("/")
            start, end = (int(x) for x in span.split("-"))
            total = int(total)
        except ValueError:
            raise GraphError(400, "invalidRange", "Content-Range is missing or invalid.")
        if start != len(s["data"]) or end - start + 1 != len(data):
            raise GraphError(416, "invalidRange", f"Expected the range to start at {len(s['data'])}.")
        s["data"] += data
        s["size"] = total
        if len(s["data"]) < total:
            return self.send_json(202, {"expirationDateTime": iso(s["expires"]), "nextExpectedRanges": [f"{len(s['data'])}-"]})
        with d.lock:
            d.sessions.pop(sid, None)
            full, created = d.write(s["path"], bytes(s["data"]), s["conflict"], s["if_match"])
            return self.send_json(201 if created else 200, d.item(full, self.base()))

    # Rotas da API

    def resolve(self, ref):
        """`root`, `root:/a/b` ou `items/{id}` (com `:/nome` opcional) → caminho local."""
        d = self.drive
        head, _, sub = ref.partition(":")
        base = d.root if head == "root" else d.by_id(head[len("items/") :])
        return d.fs_path(os.path.join(d.rel(base), sub.strip("/"))) if sub.strip("/") else base

    def route(self, method, path, query, body, headers):
        d = self.drive
        if path == "/$batch" and method == "POST":
            return self.batch(json.loads(body or b"{}"))
        if path in ("/me/drive", "/me/drive/") and method == "GET":
            return 200, {"id": d.drive_id, "driveType": "personal", "quota": self.quota()}, {}
        if not path.startswith("/me/drive/"):
            raise not_found()
        rest = urllib.parse.unquote(path[len("/me/drive/") :])
        # root | root:/a/b: | items/{id} | items/{id}:/nome: , seguidos de /ação opcional
        m = ITEM_REF.fullmatch(rest)
        if not m:
            raise not_found()
        head, sub, action = m.group(1), m.group(2), m.group(3) or ""
        full = self.resolve(head + (":" + sub if sub else ""))
        base = self.base()
        if action == "" and method == "GET":
            return 200, self.select(d.item(full, base), query), {}
        if action == "" and method == "DELETE":
            if not os.path.exists(full) or full == d.root:
                raise not_found()
            d.check_if_match(full, headers.get("If-Match"))
            shutil.rmtree(full) if os.path.isdir(full) else os.unlink(full)
            return 204, None, {}
        if action == "children" and method == "GET":
            return 200, self.children(full, query, base), {}
        if action == "children" and method == "POST":
            return self.mkdir(full, json.loads(body or b"{}"), base)
        if action == "content" and method == "PUT":
            conflict = query.get("@microsoft.graph.conflictBehavior", "replace")
            full, created = d.write(full, body, conflict, headers.get("If-Match"))
            return (201 if created else 200), d.item(full, base), {}
        if action == "content" and method == "GET":
            item = d.item(full, base)
            return 302, None, {"Location": item["@microsoft.graph.downloadUrl"]}
        if action == "createUploadSession" and method == "POST":
            return self.create_session(full, json.loads(body or b"{}"), headers.get("If-Match"))
        if action == "thumbnails" and method == "GET":
            return 200, self.thumbnails(full, base, query), {}
        if action == "delta" and method == "GET":
            return self.delta(full, query, base)
        raise GraphError(405, "invalidRequest", f"{method} not supported here.")

    def quota(self):
        u = shutil.disk_usage(self.drive.root)
        return {"total": u.total, "used": u.used, "remaining": u.free, "state": "normal"}

    @staticmethod
    def select(item, query):
        sel = query.get("$select")
        if not sel:
            return item
        keep = set(sel.split(",")) | {"@odata.etag"}
        return {k: v for k, v in item.items() if k in keep}

    def children(self, folder, query, base):
        d = self.drive
        if not os.path.isdir(folder):
            raise not_found()
        names = sorted(n for n in os.listdir(folder) if not n.startswith(".graph-mock-"))
        top = int(query.get("$top", "200"))
        skip = int(query.get("$skiptoken", "0"))
        page = names[skip : skip + top]
        out = {"value": [self.select(d.item(os.path.join(folder, n), base), query) for n in page]}
        if skip + top < len(names):
            q = dict(query, **{"$skiptoken": str(skip + top)})
            out["@odata.nextLink"] = f"{base}/me/drive/items/{d.item_id(folder)}/children?{urllib.parse.urlencode(q)}"
        return out

    def mkdir(self, parent, spec, base):
        d = self.drive
        name = spec.get("name", "")
        if not name or "/" in name or "folder" not in spec:
            raise GraphError(400, "invalidRequest", "A folder name is required.")
        full = os.path.join(parent, name)
        conflict = spec.get("@microsoft.graph.conflictBehavior", "fail")
        if os.path.exists(full):
            if conflict == "fail":
                raise GraphError(409, "nameAlreadyExists", "The specified item name already exists.")
            if conflict == "rename":
                full = d.free_name(full)
            elif os.path.isdir(full):
                return 200, d.item(full, base), {}
        os.makedirs(full)
        d.touch(full, content_changed=False)
        return 201, d.item(full, base), {}

    def create_session(self, full, spec, if_match):
        d = self.drive
        conflict = spec.get("item", {}).get("@microsoft.graph.conflictBehavior", "replace")
        if os.path.exists(full):
            if conflict == "fail":
                raise GraphError(409, "nameAlreadyExists", "The specified item name already exists.")
            if conflict != "rename":
                d.check_if_match(full, if_match)
        sid = secrets.token_urlsafe(12)
        expires = time.time() + 3600
        with d.lock:
            d.sessions[sid] = {"path": full, "size": None, "data": bytearray(), "conflict": conflict, "if_match": if_match, "expires": expires}
        host = self.headers.get("Host", "localhost")
        return 200, {"uploadUrl": f"http://{host}/_upload/{sid}", "expirationDateTime": iso(expires), "nextExpectedRanges": ["0-"]}, {}

    def thumbnails(self, full, base, query):
        d = self.drive
        if os.path.isdir(full) or os.path.splitext(full)[1].lower() not in IMAGE_EXT:
            return {"value": []}
        item_id = d.item_id(full)
        host = self.headers.get("Host", "localhost")
        wanted = query.get("select", query.get("$select"))
        sizes = [s for s in THUMB_SIZES if not wanted or s in wanted.split(",")]
        entry = {"id": "0"}
        for size in sizes:
            w, h = self.thumb_dims(full, THUMB_SIZES[size])
            entry[size] = {"width": w, "height": h, "url": f"http://{host}/_thumb/{item_id}/{size}?k={secrets.token_hex(4)}"}
        return {"value": [entry]}

    def delta(self, folder, query, base):
        d = self.drive
        if not os.path.isdir(folder):
            raise not_found()
        token = query.get("token")
        page_size = self.server.delta_page
        if "skip" in query:
            # páginas seguintes: o instantâneo já foi tirado na primeira
            cached = d.snapshots.get("pages:" + query["skip"])
            if cached is None:
                raise GraphError(410, "resyncRequired", "The delta page is no longer valid.")
            items, new, offset = cached
        else:
            items, new = d.delta(folder, token, base)
            offset = 0
        page = items[offset : offset + page_size]
        page = [self.select(i, query) if "deleted" not in i else i for i in page]
        link = f"{base}/me/drive/items/{d.item_id(folder)}/delta"
        sel = {"$select": query["$select"]} if "$select" in query else {}
        if offset + page_size < len(items):
            key = secrets.token_urlsafe(8)
            d.snapshots["pages:" + key] = (items, new, offset + page_size)
            return 200, {"value": page, "@odata.nextLink": f"{link}?{urllib.parse.urlencode(dict(sel, skip=key))}"}, {}
        return 200, {"value": page, "@odata.deltaLink": f"{link}?{urllib.parse.urlencode(dict(sel, token=new))}"}, {}

    def batch(self, spec):
        reqs = spec.get("requests", [])
        if len(reqs) > MAX_BATCH:
            raise GraphError(400, "invalidRequest", f"A batch can have at most {MAX_BATCH} requests.")
        out = []
        for r in reqs:
            url = urllib.parse.urlsplit(r.get("url", ""))
            q = dict(urllib.parse.parse_qsl(url.query, keep_blank_values=True))
            body = json.dumps(r["body"]).encode() if "body" in r else b""
            try:
                status, rb, headers = self.route(r.get("method", "GET"), url.path, q, body, r.get("headers", {}))
                out.append({"id": r.get("id"), "status": status, "headers": headers, "body": rb if not isinstance(rb, bytes) else None})
            except GraphError as e:
                out.append({"id": r.get("id"), "status": e.status, "headers": e.headers, "body": {"error": {"code": e.code, "message": e.message}}})
            except FileNotFoundError:
                out.append({"id": r.get("id"), "status": 404, "body": {"error": {"code": "itemNotFound", "message": "The resource could not be found."}}})
        return 200, {"responses": out}, {}


def make_server(root, port=0, host="127.0.0.1", token="token-de-teste", etag_drift=10.0, drift_step=3.0, latency=0.0, delta_page=200, quiet=True):
    server = ThreadingHTTPServer((host, port), Handler)
    server.daemon_threads = True
    server.drive = Drive(root, etag_drift, drift_step)
    server.token, server.latency, server.delta_page, server.quiet = token, latency, delta_page, quiet
    return server


def seed(root, src):
    """Copia `src` para `root` se a unidade estiver vazia (primeiro arranque do contentor)."""
    if src and os.path.isdir(src) and not os.listdir(root):
        shutil.copytree(src, os.path.join(root, "Imagens"), ignore=shutil.ignore_patterns("*.py", "*.json", "*.md", "__pycache__"))


def main():
    env = os.environ.get
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--root", default=env("GRAPH_MOCK_ROOT", "/data"))
    p.add_argument("--host", default=env("GRAPH_MOCK_HOST", "0.0.0.0"))
    p.add_argument("--port", type=int, default=int(env("GRAPH_MOCK_PORT", "8181")))
    p.add_argument("--token", default=env("GRAPH_MOCK_TOKEN", "token-de-teste"))
    p.add_argument("--etag-drift", type=float, default=float(env("GRAPH_MOCK_ETAG_DRIFT", "10")), help="segundos em que o eTag continua a mudar depois de uma alteração")
    p.add_argument("--drift-step", type=float, default=float(env("GRAPH_MOCK_DRIFT_STEP", "3")))
    p.add_argument("--latency", type=float, default=float(env("GRAPH_MOCK_LATENCY", "0")), help="atraso por pedido, em segundos")
    p.add_argument("--delta-page", type=int, default=int(env("GRAPH_MOCK_DELTA_PAGE", "200")))
    p.add_argument("--seed", default=env("GRAPH_MOCK_SEED"))
    p.add_argument("--verbose", action="store_true")
    a = p.parse_args()
    os.makedirs(a.root, exist_ok=True)
    seed(a.root, a.seed)
    server = make_server(a.root, a.port, a.host, a.token, a.etag_drift, a.drift_step, a.latency, a.delta_page, quiet=not a.verbose)
    print(f"Graph simulada em http://{a.host}:{server.server_address[1]}{API} sobre {a.root}", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
