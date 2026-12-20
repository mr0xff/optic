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
