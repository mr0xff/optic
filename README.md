# Optic

Visualizador de imagens GTK4/Libadwaita para Debian que abre fotos instantaneamente e
permite selecionar e copiar o texto contido nelas. Protótipo em Python (PyGObject),
a portar para Rust (gtk4-rs). O guia completo de desenvolvimento está em [CLAUDE.md](CLAUDE.md).

## Compilar e executar (Debian 13)

Instalar as dependências listadas em CLAUDE.md → *Ambiente de desenvolvimento no Debian*, e depois:

```bash
meson setup build --prefix="$PWD/_install"
meson install -C build
OPTIC_DEBUG_TIMING=1 _install/bin/optic foto.jpg
```

`meson test -C build` corre os testes do visualizador e do motor OCR e valida `.desktop`, metainfo e GSettings.
Os resultados do OCR ficam em cache em `~/.cache/optic/ocr/` (chave: caminho, mtime, tamanho, motor e idiomas).
Para a implementação Rust (Fase 4): `meson setup build -Dimpl=rust`.

## Estrutura

| Pasta | Conteúdo |
| --- | --- |
| `data/` | Blueprint, GResource, `.desktop`, metainfo, GSettings e ícone (partilhado pelas duas implementações) |
| `src/` | Implementação Python (Fases 1–3) |
| `rust/` | Implementação Rust (Fase 4) |
| `tests/` | Testes do motor OCR e fixtures partilhadas |
| `debian/` | Empacotamento (Fase 5) |

## Utilização

| Ação | Teclado | Rato / touchpad |
| --- | --- | --- |
| Imagem anterior / seguinte | `←` / `→` (também `Page Up` / `Page Down`) | Deslizar com dois dedos; botões laterais do rato |
| Primeira / última imagem | `Home` / `End` | — |
| Aproximar / afastar | `+` / `-` | `Ctrl` + roda; pinça |
| Ajustar à janela / tamanho real | `0` / `1` | Duplo clique alterna entre os dois |
| Mover a imagem ampliada | — | Arrastar; roda (com `Shift` na horizontal) |
| Abrir | `Ctrl+O` | Arrastar um ficheiro para a janela |
| Modo texto (reconhecer e mostrar o texto) | `Ctrl+T` | Botão na barra superior |
| Selecionar texto (modo texto) | `Ctrl+A` tudo; `Esc` limpa | Arrastar sobre as palavras; duplo clique = palavra, triplo = linha; `Shift`+clique estende |
| Copiar texto | `Ctrl+C` seleção; `Ctrl+Shift+C` tudo | Botão direito (ou toque longo): Copiar, Copiar tudo, Selecionar tudo |

## Medições

Medidas com `OPTIC_DEBUG_TIMING=1 _install/bin/optic foto.jpg` (média de 5 arranques, cache de disco quente).
A foto é um JPEG de 4000×3000 (12 MP) gerado para teste. RSS lido em `/proc/<pid>/status`
com uma imagem aberta e a seguinte já pré-carregada.

| Meta | Alvo Python | Resultado | Hardware | Data |
| --- | --- | --- | --- | --- |
| Primeiro frame visível | ≤ 400 ms | ~355 ms | Intel i5-6500, HD Graphics 530, 16 GB, Debian 13 | 2026-12-19 |
| Mudar para a imagem seguinte (12 MP) | ≤ 250 ms | 45–70 ms (com pré-carregamento) | idem | 2026-12-19 |
| Memória com uma foto de 12 MP aberta | ≤ 250 MB | ~223 MB (pico 254 MB) | idem | 2026-12-19 |
| OCR de uma página A4 a 300 dpi | ≤ 3 s | ~0,94 s (Tesseract 5.5, `por+eng`, 3 threads) | idem | 2026-12-19 |
| Frames perdidos ao fazer zoom durante o OCR | 0 | 0 (180 frames a 16,7 ms; o único de 33 ms também ocorre sem OCR) | idem | 2026-12-19 |

Repartição do primeiro frame: ~205 ms até a janela começar a ser criada (interpretador, PyGObject,
GTK ~105 ms, `Adw.init` ~70 ms), ~60 ms até ao `map` (inicialização do renderer), ~45 ms de
decodificação em paralelo e ~60 ms para o primeiro frame com a textura (upload para a GPU).
O peso do arranque do Python confirma que os 150 ms só são realistas na Fase 4 (Rust).
