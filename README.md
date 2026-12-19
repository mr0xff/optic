# Optic

Visualizador de imagens GTK4/Libadwaita para Debian que abre fotos instantaneamente e
permite selecionar e copiar o texto contido nelas, escrito em Rust (gtk4-rs). O guia completo
de desenvolvimento está em [CLAUDE.md](CLAUDE.md). O protótipo em Python (PyGObject) das Fases 1–3
foi removido; está na tag `prototipo-python`.

![O Optic a mostrar a foto de um menu de café](data/screenshots/visualizador.png)

## O que faz

**Abre fotos de imediato.** A imagem aparece antes de tudo o resto, com a orientação EXIF correta.
Zoom com a roda, pinça ou teclado, arrasto quando a imagem é maior do que a janela, e as setas (ou
deslizar com dois dedos) passam para a foto anterior ou seguinte da mesma pasta.

**Seleciona e copia o texto das imagens.** `Ctrl+T` liga o modo texto: o OCR (Tesseract) corre em
segundo plano e cada palavra fica selecionável como num documento. Arrasta-se por ordem de leitura,
duplo clique escolhe uma palavra, triplo clique uma linha, e `Ctrl+C` copia com as quebras de linha
e os parágrafos.

![Modo texto: as palavras reconhecidas estão realçadas e a secção do pequeno-almoço está selecionada](data/screenshots/modo-texto.png)

**Recorta, roda e endireita.** `Ctrl+E` abre o editor: rodar 90°, espelhar, endireitar até ±45°,
recortar à mão ou numa proporção fixa, anular e refazer. O original só muda quando o utilizador o
pede; por omissão o Optic grava uma cópia ao lado (`nome (editada).jpg`) com os metadados preservados.
Fora do editor, `Ctrl+R` roda a foto para a direita e guarda-a logo (`Ctrl+Shift+R` para a esquerda);
num JPEG muda só a orientação EXIF, sem perder qualidade.

![Editor: a foto de um pôr do sol endireitada 4° e recortada em 16:9](data/screenshots/editor.png)

## Compilar e executar (Debian 13)

Instalar as dependências listadas em CLAUDE.md → *Ambiente de desenvolvimento no Debian*, e depois:

```bash
meson setup build --buildtype=release --prefix="$PWD/_install"
meson install -C build
meson test -C build               # `cargo test` (inclui tests/fixtures) e validação de .desktop, metainfo e GSettings
OPTIC_DEBUG_TIMING=1 _install/bin/optic foto.jpg
```

Os resultados do OCR ficam em cache em `~/.cache/optic/ocr/` (chave: caminho, mtime, tamanho, motor e idiomas).

Para verificar a interface sem rato nem ecrã à frente, `rust/examples/harness.rs` arranca a janela dentro
do processo e executa ações (capturas, zoom, seleção, área de transferência e, na v2, edições como
`edit:cw;edit:s12;edit:whole`); ver o comentário no topo. `build-aux/capturas.sh` usa-o para
regenerar as capturas de `data/screenshots/` a partir de imagens de demonstração geradas.

## Pacote Debian

O pacote compila sem rede a partir do tarball de `meson dist`, que inclui
as crates em `rust/vendor` (`build-aux/dist-vendor.sh`). Requer `debhelper devscripts lintian` além
das dependências de compilação.

```bash
build-aux/make-deb.sh            # parte do último commit; resultado em _deb/
sudo apt install ./_deb/optic_0.1.0-1_amd64.deb
xdg-mime default io.github.mr0xff.Optic.desktop image/jpeg image/png image/webp image/gif image/tiff image/bmp
```

O script corre `dpkg-buildpackage -us -uc` sobre o tarball e falha se o `lintian` encontrar erros.

## Integração contínua e versões

Os workflows do GitHub Actions correm num contentor Debian 13, com as mesmas versões de GTK e
Libadwaita do ambiente de desenvolvimento:

- **CI** (`.github/workflows/ci.yml`): em cada push na `main` e em cada pull request, compila e corre
  `meson test` (testes unitários, fixtures de OCR e validação do `.desktop`, da metainfo e do GSettings).
- **Release** (`.github/workflows/release.yml`): quando se publica uma release no GitHub, gera o pacote
  com `build-aux/make-deb.sh` e anexa-lhe o `.deb`, o tarball das fontes (com as crates), o `.dsc`, o
  `.debian.tar.xz` e o `SHA256SUMS`. Nos pull requests que mexem no empacotamento só gera os ficheiros,
  como verificação, e deixa-os nos artefactos da execução.

Para publicar uma versão:

1. Atualizar a versão em `meson.build` e `rust/Cargo.toml`, acrescentar uma entrada em
   `debian/changelog` (`dch -v X.Y.Z-1`) e um `<release>` na metainfo; integrar na `main`.
2. No GitHub, *Releases → Draft a new release*, criar a tag `vX.Y.Z` sobre a `main` e publicar.
   O workflow falha se a tag não corresponder às versões de `meson.build`, `rust/Cargo.toml` e
   `debian/changelog`.

## Estrutura

| Pasta | Conteúdo |
| --- | --- |
| `data/` | Blueprint, GResource, `.desktop`, metainfo, GSettings, ícone e página de manual |
| `rust/` | Código da aplicação (Cargo), testes unitários, `tests/fixtures.rs` e `examples/harness.rs` |
| `tests/fixtures/` | Imagens com texto conhecido e resultados esperados do OCR |
| `build-aux/` | Scripts de `meson dist` (crates vendorizadas) e de geração do `.deb` |
| `debian/` | Empacotamento (Fase 5) |
| `.github/workflows/` | CI (testes) e geração dos artefactos de cada release |

## Utilização

| Ação | Teclado | Rato / touchpad |
| --- | --- | --- |
| Imagem anterior / seguinte | `←` / `→` (também `Page Up` / `Page Down`) | Deslizar com dois dedos; botões laterais do rato |
| Primeira / última imagem | `Home` / `End` | — |
| Aproximar / afastar | `+` / `-` | `Ctrl` + roda; pinça |
| Ajustar à janela / tamanho real | `0` / `1` | Duplo clique alterna entre os dois |
| Mover a imagem ampliada | — | Arrastar; roda (com `Shift` na horizontal) |
| Abrir | `Ctrl+O` | Arrastar um ficheiro para a janela |
| Mudar o nome (a extensão fica igual) | `F2`; `Enter` confirma, `Esc` cancela | Clicar no nome do ficheiro na barra superior |
| Rodar 90° e guardar (direita / esquerda) | `Ctrl+R` / `Ctrl+Shift+R` | — |
| Editar (recortar, rodar, endireitar) | `Ctrl+E`; no editor, `Ctrl+S` guarda uma cópia e `Esc` cancela | Botão "Editar" na barra superior |
| Modo texto (reconhecer e mostrar o texto) | `Ctrl+T` | Botão na barra superior |
| Selecionar texto (modo texto) | `Ctrl+A` tudo; `Esc` limpa | Arrastar sobre as palavras; duplo clique = palavra, triplo = linha; `Shift`+clique estende |
| Copiar texto | `Ctrl+C` seleção; `Ctrl+Shift+C` tudo | Botão direito (ou toque longo): Copiar, Copiar tudo, Selecionar tudo |

## Medições

Medidas com `OPTIC_DEBUG_TIMING=1 _install/bin/optic foto.jpg` (média de 5 arranques, cache de disco quente).
A foto é um JPEG de 4000×3000 (12 MP) gerado para teste. RSS lido em `/proc/<pid>/status`
com uma imagem aberta e a seguinte já pré-carregada.

### Protótipo Python (histórico, tag `prototipo-python`)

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

### Rust (Fase 4)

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

## Autor

Criado por **Cristo Muaco (Samurai)** — [LinkedIn](https://www.linkedin.com/in/cristo-muaco).
Distribuído sob a licença [GPL-3.0-or-later](LICENSE).
