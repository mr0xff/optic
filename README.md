# Optic

Visualizador de imagens GTK4/Libadwaita para Debian que abre fotos instantaneamente e permite
selecionar e copiar o texto contido nelas. Escrito em Rust (gtk4-rs); o reconhecimento de texto é
local, com o Tesseract, e as imagens nunca saem do computador.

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

## Instalar

### Pacote `.deb` (Debian 13)

O pacote é para o Debian 13 (trixie) em `amd64`, que traz o GTK 4.18 e a Libadwaita 1.7 de que o
Optic precisa. Cada versão está na página [Releases](https://github.com/mr0xff/optic/releases/latest),
com o `SHA256SUMS` para verificar o ficheiro descarregado:

```bash
wget https://github.com/mr0xff/optic/releases/download/v0.2.0/optic_0.2.0-1_amd64.deb \
     https://github.com/mr0xff/optic/releases/download/v0.2.0/SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
sudo apt install ./optic_0.2.0-1_amd64.deb
```

O `apt` instala também o Tesseract com os idiomas português e inglês. O Optic fica no menu de
aplicações e no "Abrir com" do gestor de ficheiros. Para o tornar o visualizador predefinido de
imagens, escolha-o em *Definições → Aplicações predefinidas* ou corra:

```bash
xdg-mime default io.github.mr0xff.Optic.desktop image/jpeg image/png image/webp image/gif image/tiff image/bmp
```

**Ajustar o reconhecimento de texto.** Em Preferências (`Ctrl+,` ou menu principal → Preferências)
escolhe-se:

- **Idiomas:** um interruptor por cada idioma do Tesseract instalado. Por omissão, português e inglês.
- **Tipo de texto:** "Automático" para páginas e documentos, "Bloco único" para um parágrafo
  recortado, "Texto disperso" para capturas de ecrã, placas e interfaces.
- **Precisão:** "Rápida" faz uma só leitura, "Equilibrada" lê outra vez quando a primeira é fraca,
  "Minuciosa" tenta sempre tudo.
- **Confiança mínima:** entre 20 % e 80 % (40 % por omissão). As palavras com menos confiança são
  ignoradas.

As alterações aplicam-se logo à imagem aberta. Para ler outros idiomas, instale-os e abra o Optic de
novo; por exemplo, espanhol:

```bash
sudo apt install tesseract-ocr-spa
```

As mesmas opções existem no GSettings (`gsettings list-recursively io.github.mr0xff.Optic`).

Para desinstalar: `sudo apt remove optic`.

### A partir do código-fonte

Instalar as dependências de compilação (todas dos repositórios do Debian 13) e compilar com o Meson:

```bash
sudo apt install cargo rustc libgtk-4-dev libadwaita-1-dev libgexiv2-dev \
  blueprint-compiler meson ninja-build tesseract-ocr tesseract-ocr-por tesseract-ocr-eng \
  desktop-file-utils appstream gettext
git clone https://github.com/mr0xff/optic.git && cd optic
meson setup build --buildtype=release
meson compile -C build
sudo meson install -C build      # em /usr/local
```

Também se pode gerar o `.deb` localmente com `build-aux/make-deb.sh` (ver [Desenvolvimento](#desenvolvimento)).

## Utilização

| Ação | Teclado | Rato / touchpad |
| --- | --- | --- |
| Imagem anterior / seguinte | `←` / `→` (também `Page Up` / `Page Down`) | Deslizar com dois dedos; botões laterais do rato |
| Primeira / última imagem | `Home` / `End` | — |
| Aproximar / afastar | `+` / `-` | Roda do rato (à volta do cursor); pinça ou `Ctrl` + deslizar no touchpad |
| Ajustar à janela / tamanho real | `0` / `1` | Duplo clique alterna entre os dois |
| Mover a imagem ampliada | — | Arrastar; deslizar com dois dedos no touchpad; `Shift` + roda na horizontal |
| Abrir | `Ctrl+O` | Arrastar um ficheiro para a janela |
| Mudar o nome (a extensão fica igual) | `F2`; `Enter` confirma, `Esc` cancela | Clicar no nome do ficheiro na barra superior |
| Rodar 90° e guardar (direita / esquerda) | `Ctrl+R` / `Ctrl+Shift+R` | — |
| Editar (recortar, rodar, endireitar) | `Ctrl+E`; no editor, `Ctrl+S` guarda uma cópia, `Ctrl+C` copia o resultado e `Esc` cancela | Botão "Editar" na barra superior; "Guardar ▾" → Substituir original |
| Anular / refazer (editor) | `Ctrl+Z` / `Ctrl+Shift+Z` | Botões na barra do editor |
| Endireitar (editor) | `[` / `]` (±0,5°) | Deslizador no painel, de −45° a 45° |
| Mover / redimensionar o recorte (editor) | Setas / `Shift`+setas | Arrastar o interior ou as 8 pegas |
| Modo texto (reconhecer e mostrar o texto) | `Ctrl+T` | Botão na barra superior |
| Selecionar texto (modo texto) | `Ctrl+A` tudo; `Esc` limpa | Arrastar sobre as palavras; duplo clique = palavra, triplo = linha; `Shift`+clique estende |
| Copiar a imagem | `Ctrl+C` (sem texto selecionado); a foto inteira, já com a orientação certa | — |
| Copiar texto | `Ctrl+C` seleção; `Ctrl+Shift+C` tudo | Botão direito (ou toque longo): Copiar, Copiar tudo, Selecionar tudo |
| Preferências (idiomas e reconhecimento de texto) | `Ctrl+,` | Menu principal → Preferências |
| Atalhos de teclado | `Ctrl+?` | Menu principal → Atalhos de teclado |
| Fechar a janela / sair | `Ctrl+W` / `Ctrl+Q` | — |

Os resultados do OCR ficam em cache em `~/.cache/optic/ocr/`; uma imagem já lida mostra o texto de imediato.

## Desenvolvimento

O guia do projeto (metas, arquitetura, regras e roadmap) está em [CLAUDE.md](CLAUDE.md); as medições
de desempenho em [docs/medicoes.md](docs/medicoes.md). O protótipo em Python das Fases 1–3 está na tag
`prototipo-python`.

Para trabalhar no código, instalar num prefixo local e correr os testes:

```bash
meson setup build --buildtype=release --prefix="$PWD/_install"
meson install -C build
meson test -C build               # testes unitários, fixtures de OCR e validação de .desktop, metainfo e GSettings
OPTIC_DEBUG_TIMING=1 _install/bin/optic foto.jpg   # escreve os tempos de arranque, navegação e OCR
```

`rust/examples/harness.rs` arranca a janela dentro do processo e executa ações sem rato nem ecrã
(capturas, zoom, seleção, edição; ver o comentário no topo). `build-aux/capturas.sh` usa-o para
regenerar as capturas de `data/screenshots/`.

**Pacote Debian.** `build-aux/make-deb.sh` gera o `.deb` em `_deb/` a partir do último commit: o
tarball de `meson dist` inclui as crates em `rust/vendor`, para o pacote compilar sem rede, e o
`lintian` faz o script falhar se encontrar erros. Requer `debhelper devscripts lintian`.

**CI e versões.** Os workflows do GitHub Actions correm num contentor Debian 13. O `ci.yml` compila e
corre o `meson test` em cada push na `main` e em cada pull request. O `release.yml` corre quando se
publica uma release no GitHub e anexa-lhe o `.deb`, o tarball das fontes, o `.dsc`, o
`.debian.tar.xz` e o `SHA256SUMS`. Nos pull requests que mexem no empacotamento só gera os ficheiros,
como verificação. Para publicar uma versão:

1. Atualizar a versão em `meson.build` e `rust/Cargo.toml`, acrescentar uma entrada em
   `debian/changelog` (`dch -v X.Y.Z-1`), um `<release>` na metainfo e a versão dos comandos de
   [Instalar](#instalar); integrar na `main`.
2. No GitHub, *Releases → Draft a new release*, criar a tag `vX.Y.Z` sobre a `main` e publicar.
   O workflow falha se a tag não corresponder às versões de `meson.build`, `rust/Cargo.toml` e
   `debian/changelog`.

| Pasta | Conteúdo |
| --- | --- |
| `data/` | Blueprint, GResource, `.desktop`, metainfo, GSettings, ícone, página de manual e capturas |
| `rust/` | Código da aplicação (Cargo), testes (`tests/`) e `examples/harness.rs` |
| `tests/fixtures/` | Imagens com texto conhecido e resultados esperados do OCR |
| `build-aux/` | Crates no tarball de `meson dist`, geração do `.deb` e das capturas |
| `debian/` | Empacotamento Debian |
| `docs/` | Medições e planos (Flatpak e KDE Plasma) |
| `.github/workflows/` | CI (testes) e artefactos de cada release |

## Autor

Criado por **Cristo Muaco (Samurai)** — [LinkedIn](https://www.linkedin.com/in/cristo-muaco).
Distribuído sob a licença [GPL-3.0-or-later](LICENSE).
