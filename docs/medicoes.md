# Medições de desempenho

Números das metas de [CLAUDE.md](../CLAUDE.md) → *Visão e metas*, medidos no hardware de referência.

Medidas com `OPTIC_DEBUG_TIMING=1 _install/bin/optic foto.jpg` (média de 5 arranques, cache de disco quente).
A foto é um JPEG de 4000×3000 (12 MP) gerado para teste. RSS lido em `/proc/<pid>/status`
com uma imagem aberta e a seguinte já pré-carregada.

## Protótipo Python (histórico, tag `prototipo-python`)

| Meta | Alvo Python | Resultado | Hardware | Data |
| --- | --- | --- | --- | --- |
| Primeiro frame visível | ≤ 400 ms | ~355 ms | Intel i5-6500, HD Graphics 530, 16 GB, Debian 13 | 2026-12-19 |
| Mudar para a imagem seguinte (12 MP) | ≤ 250 ms | 45–70 ms (com pré-carregamento) | idem | 2026-12-19 |
| Memória com uma foto de 12 MP aberta | ≤ 250 MB | ~223 MB (pico 254 MB) | idem | 2026-12-19 |
| OCR de uma página A4 a 300 dpi | ≤ 3 s | ~0,94 s (Tesseract 5.5, `por+eng`, 3 threads) | idem | 2026-12-19 |
| Frames perdidos ao fazer zoom durante o OCR | 0 | 0 (180 frames a 16,7 ms; o único de 33 ms também ocorre sem OCR) | idem | 2026-12-19 |

Repartição do primeiro frame: ~205 ms até a janela começar a ser criada (interpretador, PyGObject,
GTK ~105 ms, `Adw.init` ~70 ms), ~60 ms até ao `map` (inicialização do renderer), ~45 ms de
decodificação em paralelo e ~60 ms para o primeiro frame da janela.
O peso do arranque do Python confirma que os 150 ms só são realistas na Fase 4 (Rust).

## Rust (Fase 4)

Mesmo método, binário compilado em `release`.

| Meta | Alvo Rust | Resultado | Hardware | Data |
| --- | --- | --- | --- | --- |
| Primeiro frame visível | ≤ 150 ms | ~230 ms (**falha**; ver abaixo) | Intel i5-6500, HD Graphics 530, 16 GB, Debian 13 | 2026-12-19 |
| Mudar para a imagem seguinte (12 MP) | ≤ 100 ms | 45–70 ms (com pré-carregamento) | idem | 2026-12-19 |
| Memória com uma foto de 12 MP aberta | ≤ 120 MB | ~200 MB (**falha**; ~165 MB sem a seguinte pré-carregada) | idem | 2026-12-19 |
| OCR de uma página A4 a 300 dpi | ≤ 2 s | ~0,94 s (o mesmo binário `tesseract`) | idem | 2026-12-19 |
| Frames perdidos ao fazer zoom durante o OCR | 0 | 0 (179–180 frames a 16,7 ms; o frame ocasional de 33 ms também ocorre sem OCR) | idem | 2026-12-19 |

Repartição do primeiro frame (`OPTIC_DEBUG_TIMING=1` escreve as fases): ~85 ms até ao `startup`
(`gtk::init` ~20 ms, tema de ícones ~18 ms, `adw::init` ~45 ms, quase todo a carregar o CSS da
Adwaita; o portal de definições não pesa), ~12 ms a criar a janela a partir do `.ui`, ~60 ms até ao
`map` (renderer) e ~65 ms para o primeiro frame. A decodificação (~27 ms) corre em paralelo e não
está no caminho crítico: com uma imagem de 600×900 o primeiro frame demora o mesmo.

**Limite do hardware de referência:** uma janela Adwaita vazia, só com `HeaderBar`, demora ~195 ms
até ao primeiro frame e ocupa ~123 MB de RSS nesta máquina (bibliotecas e driver Mesa partilhados;
só ~32 MB anónimos). As metas de 150 ms e 120 MB estão abaixo desse mínimo: o Optic acrescenta
~35 ms e, na memória, a textura de 12 MP (~40 MB) mais a imagem seguinte pré-carregada (~36 MB).

## OneDrive pelo GVfs (spike O1 do [plano do OneDrive](onedrive.md))

Medido com `rust/examples/cloud_probe.rs` no i5-6500 (Debian 13, `gvfs-backends` 1.57.2), numa
ligação doméstica, contra uma conta OneDrive pessoal ligada nas Contas online do GNOME. As escritas
foram feitas numa pasta de teste, apagada no fim. A foto de teste é um JPEG de 4000×3000 com ruído
(1,66 MB; uma foto real de telemóvel tem 3–5 MB).

| Operação | Resultado | Data |
| --- | --- | --- |
| Listar uma pasta (pedido à rede) | mediana 523 ms, p90 683 ms, máx. 2 s (318 pastas) | 2026-12-20 |
| Listar a mesma pasta outra vez (cache do `gvfsd`, válida 60 s) | 9–17 ms | 2026-12-20 |
| Percorrer a árvore inteira da conta | 318 pastas e 3 888 itens em 180 s sem terminar | 2026-12-20 |
| `query_info` | 3–8 ms (vem da cache do `gvfsd`, não da rede) | 2026-12-20 |
| Transferir 1,66 MB (`gio::File::copy`) | 3,0 s a frio, 1,7 s à segunda (sem cache de conteúdo); primeiros bytes aos 1,1–1,8 s | 2026-12-20 |
| Transferir 118 KB pela montagem FUSE | 1,1 s | 2026-12-20 |
| Enviar 1,66 MB / 118 KB (`gio copy`) | 7,4 s / 4,1 s | 2026-12-20 |
| `replace` de 118 KB | ~3,1 s | 2026-12-20 |
| Renomear (`set_display_name`) | 1,3 s | 2026-12-20 |
| Criar pasta | 2,4 s | 2026-12-20 |
| Miniatura do servidor (`preview::icon`) | 96×72 px (~2 KB) seja qual for o tamanho pedido; 0,6–1 s; só aparece na listagem algum tempo depois do envio | 2026-12-20 |

### Lado Graph (tarefa 1.6)

Mesma conta e máquina, pela Microsoft Graph v1.0 com o token das Contas online do GNOME. Cada
pedido abriu uma ligação nova (`curl`), que custou 0,6–0,9 s de TLS; um cliente com a ligação
reutilizada poupa esse tempo a partir do segundo pedido.

| Operação | Resultado | Data |
| --- | --- | --- |
| Token do GOA (`EnsureCredentials` + `GetAccessToken`, D-Bus) | 8–11 ms | 2026-12-20 |
| `GET` de um item ou da unidade | 1,4–2,9 s | 2026-12-20 |
| Criar pasta (`POST …/children`) | 2,2 s | 2026-12-20 |
| `PUT` de 118 KB (com ou sem `If-Match`) | 2,4–3,5 s | 2026-12-20 |
| `PUT` de 1,66 MB | 8,7 s | 2026-12-20 |
| `PUT` recusado (409 nome ocupado / 412 `If-Match`) | 2,3–5,7 s | 2026-12-20 |
| Lista de miniaturas de um item | 2,1 s | 2026-12-20 |
| Transferir uma miniatura (96 / 176 / 800 px; 2 / 4 / 30 KB) | 1,3–1,5 s cada | 2026-12-20 |
| `$batch` com 2 pedidos de miniaturas | 1,5 s | 2026-12-20 |
| `/delta`: primeira volta (3 itens) / sem mudanças / incremental | 2,2 s / 1,4 s / 1,8 s | 2026-12-20 |
| `DELETE` de uma pasta | 2,2 s | 2026-12-20 |
| eTag depois de um envio | muda sozinho durante 10–20 s; cTag e data estáveis | 2026-12-20 |
| Ficheiro enviado pela Graph visível na listagem do GVfs | ~60 s (cache do `gvfsd`) | 2026-12-20 |
