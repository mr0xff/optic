#!/usr/bin/env python3
"""Testes da Graph simulada, sem Docker: `python3 -m unittest test_graph_mock.py`."""

import http.client
import json
import os
import shutil
import tempfile
import threading
import time
import unittest
import urllib.parse

import graph_mock

FIXTURES = os.path.join(os.path.dirname(__file__), "..", "..", "fixtures")
TOKEN = "token-de-teste"


class GraphMockTest(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="graph-mock-")
        os.makedirs(os.path.join(self.root, "Fotos"))
        shutil.copy(os.path.join(FIXTURES, "cartao-foto.jpg"), os.path.join(self.root, "Fotos", "cartao.jpg"))
        self.server = graph_mock.make_server(self.root, etag_drift=0.6, drift_step=0.2, delta_page=3)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.port = self.server.server_address[1]

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        shutil.rmtree(self.root)

    def call(self, method, path, body=None, headers=None, token=TOKEN):
        url = urllib.parse.urlsplit(path)
        if url.netloc:
            path = url.path + ("?" + url.query if url.query else "")
        elif not path.startswith("/_"):
            path = "/v1.0" + path
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        h = dict(headers or {})
        if token:
            h["Authorization"] = f"Bearer {token}"
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
            h["Content-Type"] = "application/json"
        conn.request(method, path, body=body, headers=h)
        r = conn.getresponse()
        data = r.read()
        conn.close()
        try:
            return r.status, json.loads(data) if data else None, dict(r.getheaders())
        except ValueError:
            return r.status, data, dict(r.getheaders())

    def item(self, path):
        status, body, _ = self.call("GET", f"/me/drive/root:/{urllib.parse.quote(path)}:")
        self.assertEqual(status, 200, body)
        return body

    def wait_stable(self):
        time.sleep(0.8)

    def test_sem_token_da_401(self):
        self.assertEqual(self.call("GET", "/me/drive", token=None)[0], 401)
        self.assertEqual(self.call("GET", "/me/drive", token="outro")[0], 401)
        status, body, _ = self.call("GET", "/me/drive")
        self.assertEqual((status, body["driveType"]), (200, "personal"))

    def test_item_por_caminho_e_por_id(self):
        it = self.item("Fotos/cartao.jpg")
        self.assertEqual(it["name"], "cartao.jpg")
        self.assertIn("image", it)
        self.assertEqual(it["parentReference"]["path"], "/drive/root:/Fotos")
        status, by_id, _ = self.call("GET", f"/me/drive/items/{it['id']}?$select=id,name,cTag")
        self.assertEqual((status, by_id["name"], set(by_id)), (200, "cartao.jpg", {"id", "name", "cTag"}))
        self.assertEqual(self.call("GET", "/me/drive/root:/Fotos/nao-existe.jpg:")[0], 404)
        self.assertEqual(self.call("GET", "/me/drive/root:/../../etc/passwd:")[0], 400)

    def test_renomear_por_fora_mantem_id_e_ctag(self):
        it = self.item("Fotos/cartao.jpg")
        os.rename(os.path.join(self.root, "Fotos", "cartao.jpg"), os.path.join(self.root, "Fotos", "novo.jpg"))
        novo = self.item("Fotos/novo.jpg")
        self.assertEqual((novo["id"], novo["cTag"]), (it["id"], it["cTag"]))
        self.assertNotEqual(novo["eTag"], it["eTag"])

    def test_put_novo_com_fail_e_conflito_409(self):
        url = "/me/drive/root:/Fotos/nova.jpg:/content?@microsoft.graph.conflictBehavior=fail"
        status, it, _ = self.call("PUT", url, body=b"abc")
        self.assertEqual((status, it["size"]), (201, 3))
        status, err, _ = self.call("PUT", url, body=b"abcd")
        self.assertEqual((status, err["error"]["code"]), (409, "nameAlreadyExists"))
        with open(os.path.join(self.root, "Fotos", "nova.jpg"), "rb") as f:
            self.assertEqual(f.read(), b"abc")

    def test_if_match_com_ctag_e_etag_que_muda_sozinho(self):
        url = "/me/drive/root:/Fotos/cartao.jpg:/content"
        status, err, _ = self.call("PUT", url, body=b"x", headers={"If-Match": '"{00000000-0000-0000-0000-000000000000},1"'})
        self.assertEqual((status, err["error"]["code"]), (412, "notAllowed"))
        base = self.item("Fotos/cartao.jpg")
        status, depois, _ = self.call("PUT", url, body=b"v2", headers={"If-Match": base["cTag"]})
        self.assertEqual(status, 200)
        self.assertEqual(depois["id"], base["id"])
        self.assertNotEqual(depois["cTag"], base["cTag"])
        # o eTag continua a mudar sem o conteúdo mudar; o cTag fica
        self.wait_stable()
        estavel = self.item("Fotos/cartao.jpg")
        self.assertNotEqual(estavel["eTag"], depois["eTag"])
        self.assertEqual(estavel["cTag"], depois["cTag"])
        # If-Match com o eTag devolvido pelo envio falha; com o cTag passa
        self.assertEqual(self.call("PUT", url, body=b"v3", headers={"If-Match": depois["eTag"]})[0], 412)
        self.assertEqual(self.call("PUT", url, body=b"v3", headers={"If-Match": depois["cTag"]})[0], 200)
        # um cTag antigo falha
        self.assertEqual(self.call("PUT", url, body=b"v4", headers={"If-Match": base["cTag"]})[0], 412)

    def test_alteracao_por_fora_muda_ctag(self):
        base = self.item("Fotos/cartao.jpg")
        time.sleep(0.01)
        with open(os.path.join(self.root, "Fotos", "cartao.jpg"), "ab") as f:
            f.write(b"\0")
        self.assertNotEqual(self.item("Fotos/cartao.jpg")["cTag"], base["cTag"])

    def test_sessao_de_envio_por_partes_com_if_match(self):
        base = self.item("Fotos/cartao.jpg")
        status, err, _ = self.call("POST", "/me/drive/root:/Fotos/cartao.jpg:/createUploadSession", body={}, headers={"If-Match": '"c:{x},9"'})
        self.assertEqual(status, 412, err)
        status, s, _ = self.call("POST", "/me/drive/root:/Fotos/cartao.jpg:/createUploadSession", body={}, headers={"If-Match": base["cTag"]})
        self.assertEqual(status, 200, s)
        data = os.urandom(10_000)
        status, r, _ = self.call("PUT", s["uploadUrl"], body=data[:6000], headers={"Content-Range": f"bytes 0-5999/{len(data)}"}, token=None)
        self.assertEqual((status, r["nextExpectedRanges"]), (202, ["6000-"]))
        status, r, _ = self.call("PUT", s["uploadUrl"], body=data[6000:], headers={"Content-Range": f"bytes 6000-9999/{len(data)}"}, token=None)
        self.assertEqual((status, r["size"], r["id"]), (200, len(data), base["id"]))

    def test_pastas_e_apagar(self):
        status, it, _ = self.call("POST", "/me/drive/root/children", body={"name": "Teste", "folder": {}, "@microsoft.graph.conflictBehavior": "fail"})
        self.assertEqual(status, 201, it)
        self.assertEqual(self.call("POST", "/me/drive/root/children", body={"name": "Teste", "folder": {}})[0], 409)
        self.assertEqual(self.call("PUT", f"/me/drive/items/{it['id']}:/a.jpg:/content", body=b"1")[0], 201)
        self.assertEqual(self.call("DELETE", "/me/drive/root:/Teste:")[0], 204)
        self.assertFalse(os.path.exists(os.path.join(self.root, "Teste")))

    def test_filhos_com_paginas(self):
        for i in range(5):
            open(os.path.join(self.root, "Fotos", f"f{i}.jpg"), "wb").close()
        status, page, _ = self.call("GET", "/me/drive/root:/Fotos:/children?$top=4")
        names = [c["name"] for c in page["value"]]
        status, page2, _ = self.call("GET", page["@odata.nextLink"])
        names += [c["name"] for c in page2["value"]]
        self.assertEqual(len(names), 6)
        self.assertNotIn("@odata.nextLink", page2)

    def test_miniaturas_e_batch(self):
        it = self.item("Fotos/cartao.jpg")
        status, th, _ = self.call("GET", f"/me/drive/items/{it['id']}/thumbnails")
        large = th["value"][0]["large"]
        self.assertLessEqual(max(large["width"], large["height"]), 800)
        status, png, headers = self.call("GET", large["url"], token=None)
        self.assertEqual((status, headers["Content-Type"]), (200, "image/png"))
        self.assertEqual(graph_mock.image_size_bytes(png), (large["width"], large["height"]))
        reqs = [{"id": str(i), "method": "GET", "url": f"/me/drive/items/{it['id']}/thumbnails?select=medium"} for i in range(3)]
        reqs.append({"id": "x", "method": "GET", "url": "/me/drive/items/FFFFFFF!0/thumbnails"})
        status, b, _ = self.call("POST", "/$batch", body={"requests": reqs})
        by_id = {r["id"]: r for r in b["responses"]}
        self.assertEqual([by_id[str(i)]["status"] for i in range(3)], [200] * 3)
        self.assertEqual(set(by_id["0"]["body"]["value"][0]) - {"id"}, {"medium"})
        self.assertEqual(by_id["x"]["status"], 404)
        self.assertEqual(self.call("POST", "/$batch", body={"requests": reqs * 6})[0], 400)

    def test_delta_inicial_incremental_e_resync(self):
        def run(url):
            items = []
            while True:
                status, page, _ = self.call("GET", url)
                self.assertEqual(status, 200, page)
                items += page["value"]
                if "@odata.nextLink" in page:
                    url = page["@odata.nextLink"]
                else:
                    return items, page["@odata.deltaLink"]

        for i in range(4):
            open(os.path.join(self.root, "Fotos", f"f{i}.jpg"), "wb").close()
        items, link = run("/me/drive/root:/Fotos:/delta")
        self.assertEqual(len(items), 6)  # a pasta e 5 ficheiros, em 2 páginas de 3
        self.wait_stable()
        items, link = run(link)
        self.assertEqual(items, [])
        self.call("PUT", "/me/drive/root:/Fotos/nova.jpg:/content?@microsoft.graph.conflictBehavior=fail", body=b"n")
        os.unlink(os.path.join(self.root, "Fotos", "f0.jpg"))
        items, link = run(link)
        kinds = {i["name"]: ("deleted" if "deleted" in i else "folder" if "folder" in i else "file") for i in items}
        self.assertEqual(kinds, {"Fotos": "folder", "nova.jpg": "file", "f0.jpg": "deleted"})
        status, err, _ = self.call("GET", link.replace("token=", "token=x"))
        self.assertEqual((status, err["error"]["code"]), (410, "resyncRequired"))

    def test_falhas_injetadas(self):
        self.call("POST", "/_mock/faults", body={"status": 429, "retry_after": 2, "count": 1, "code": "activityLimitReached"}, token=None)
        status, err, headers = self.call("GET", "/me/drive")
        self.assertEqual((status, headers.get("Retry-After"), err["error"]["code"]), (429, "2", "activityLimitReached"))
        self.assertEqual(self.call("GET", "/me/drive")[0], 200)


if __name__ == "__main__":
    unittest.main()
