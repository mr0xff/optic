# Servidores de teste do OneDrive

Simulam os dois lados do [modelo híbrido](../../docs/onedrive.md#modelo-híbrido) sobre a mesma
unidade, sem precisar de uma conta Microsoft (tarefa 1.4 do plano):

| Serviço | Endereço | Faz de |
| --- | --- | --- |
| `webdav` (`rclone serve webdav`) | `dav://localhost:8180/` | Lado GVfs: listar, transferir, renomear |
| `graph` ([`graph_mock.py`](graph-mock/graph_mock.py)) | `http://localhost:8181/v1.0` | Microsoft Graph: item por caminho e ID, `If-Match` (eTag/cTag), `conflictBehavior`, sessões de envio, miniaturas, `$batch`, `/delta` |

Os dois montam o mesmo volume: o que se envia por um aparece no outro, como uma alteração feita
noutro dispositivo. No primeiro arranque a unidade recebe as imagens de `tests/fixtures` em
`Imagens/`. Só escutam em `127.0.0.1`.

```bash
docker compose -f tests/cloud/compose.yaml up -d --build
gio mount dav://localhost:8180/
export OPTIC_GRAPH_URL=http://localhost:8181/v1.0 OPTIC_GRAPH_TOKEN=token-de-teste
rust/target/release/examples/cloud_probe graph item Imagens/cartao-foto.jpg
rust/target/release/examples/cloud_probe list dav://localhost:8180/Imagens/
docker compose -f tests/cloud/compose.yaml down -v   # -v apaga a unidade
```

O comportamento segue o medido na conta real (tarefa 1.6): o cTag só muda com o conteúdo; o eTag
muda também com o nome e continua a mudar sozinho durante `GRAPH_MOCK_ETAG_DRIFT` segundos (10 por
omissão) depois de cada alteração; os IDs são os inodes, por isso sobrevivem a uma renomeação feita
pelo WebDAV. Os `deltaLink` vivem em memória: depois de reiniciar o serviço `graph`, dão 410
`resyncRequired`.

Controlo do simulador (sem token):

- `POST /_mock/faults` com `{"status": 429, "retry_after": 2, "count": 1, "match": "/thumbnails"}`: as próximas
  `count` respostas cujo caminho contém `match` falham com esse código;
- `POST /_mock/reset`: limpa falhas, `deltaLink` e sessões de envio;
- `GRAPH_MOCK_LATENCY=1.5`: atraso por pedido, para aproximar a latência medida na Graph real.

O simulador também corre sem Docker (`python3 tests/cloud/graph-mock/graph_mock.py --root <pasta>
--port 8181`), e os seus testes fazem parte do `meson test`:

```bash
cd tests/cloud/graph-mock && python3 -m unittest -v test_graph_mock
```
