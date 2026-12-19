# Optic — Guia de desenvolvimento

11 de dezembro de 2026

## Visão e metas

O Optic é um visualizador de imagens GTK4/Libadwaita para Debian que abre fotos instantaneamente e permite selecionar e copiar o texto contido nelas, como no Fotos do Windows. Começa como protótipo em Python (PyGObject) e é portado para Rust (gtk4-rs) sem reescrever a interface.

| Meta | Alvo protótipo Python | Alvo final Rust | Como medir |
| --- | --- | --- | --- |
| Primeiro frame visível após `optic foto.jpg` | ≤ 400 ms | ≤ 150 ms | Log com `GLib.get_monotonic_time()` entre `main()` e o primeiro `map`/frame da janela |
| Mudar para a imagem seguinte (foto de 12 MP) | ≤ 250 ms | ≤ 100 ms | Tempo entre a tecla e o frame com a nova textura |
| OCR de uma página A4 a 300 dpi | ≤ 3 s | ≤ 2 s | Tempo do motor, fora da thread da UI |
| Interface bloqueada durante o OCR | 0 ms | 0 ms | Sem quebras de frame ao fazer zoom enquanto o OCR corre |
| Memória com uma foto de 12 MP aberta | ≤ 250 MB | ≤ 120 MB | RSS em `/proc/<pid>/status` |

O alvo de 150 ms só é realista em Rust: em Python, importar o interpretador, o PyGObject, o GTK e a Libadwaita já consome uma fatia relevante desse tempo. Os números acima são metas de partida e devem ser confirmados com medições na Fase 1.

**Fora de âmbito (v1):** edição de imagens, gestão de biblioteca/álbuns, OCR de PDFs, tradução do texto. A v2 acrescenta recorte e rotação (ver [v2 — Recorte e rotação](#v2--recorte-e-rotação-plano)).

## Stack tecnológica

Toda a aplicação assenta nas mesmas bibliotecas C nas duas fases, para que a migração seja uma tradução de lógica e não uma reescrita.

| Camada | Fase Python | Fase Rust | Nota |
| --- | --- | --- | --- |
| Interface | GTK4 + Libadwaita via PyGObject | `gtk4` + `libadwaita` (gtk4-rs) | Visual GNOME nativo, gestos de touchpad (pinça, deslizar) |
| Definição de UI | Blueprint `.blp` → `.ui` | Os mesmos `.ui`, embutidos via GResource | Ficheiros reutilizados sem alterações |
| Carregamento de imagem | `Gdk.Texture` numa thread de trabalho (ver regra 1) | `gdk::Texture`, ou `glycin` para decodificação isolada | Orientação EXIF tem de ser aplicada à parte (ver riscos) |
| OCR — opção A | Binário `tesseract` com saída TSV (`subprocess`) | Crates `tesseract` ou `leptess` | Devolve caixas por palavra, com linha e bloco; empacotado no Debian |
| OCR — opção B | RapidOCR via pacote `rapidocr` + `onnxruntime` | `ort` + pré/pós-processamento próprio | Melhor em fotos; devolve caixas por **linha**, não por palavra |
| Build | Meson | Meson a chamar o Cargo | Padrão GNOME; compila Blueprint, GResource, `.desktop` e metainfo |
| Empacotamento | `.deb` via `dpkg-buildpackage` (debhelper + Meson) | O mesmo; `cargo-deb` só se se abandonar o Meson | Flatpak como alvo secundário |

O pacote Python `rapidocr-onnxruntime` está a ser descontinuado a favor de `rapidocr`, que já não instala o ONNX Runtime automaticamente ([documentação RapidOCR](https://rapidai.github.io/RapidOCRDocs/main/install_usage/rapidocr/install.md)). Recomendação: começar com Tesseract (está no Debian, dá caixas por palavra) e manter RapidOCR como segundo motor atrás da mesma interface.

O `python3-pytesseract` não existe no Debian 13. Também não faz falta: o `pytesseract` limita-se a chamar o binário `tesseract` e importa o Pillow, o que contraria a regra 1. O motor chama diretamente `tesseract <imagem> stdout -l <idiomas> tsv`, que devolve as mesmas colunas de `image_to_data` (`block_num`, `par_num`, `line_num`, `word_num`, `conf`).

Versões de referência no Debian 13 (trixie): GTK 4.18 e Libadwaita 1.7 ([gtk4](https://packages.debian.org/de/trixie/libgtk-4-dev), [libadwaita](https://packages.debian.org/tr/source/trixie/libadwaita-1)). Não usar APIs mais recentes do que estas sem verificar primeiro.

## Arquitetura

O Optic tem cinco componentes desacoplados: três vivem na thread principal do GTK e dois correm em threads de trabalho, comunicando só por mensagens.

```mermaid
flowchart LR
    subgraph principal["Thread principal (GTK)"]
        W["Janela e galeria (window.py)<br/>HeaderBar, navegação na pasta, atalhos"]
        C["OpticCanvas (canvas.py)<br/>textura, zoom e arrasto em do_snapshot()"]
        O["OcrOverlay (ocr_overlay.py)<br/>caixas, seleção e Ctrl+C"]
    end
    subgraph trabalho["Threads de trabalho"]
        L["Carregador de imagem<br/>Gdk.Texture + EXIF"]
        E["Motor OCR (ocr/)<br/>Tesseract ou RapidOCR, carregado só a pedido"]
    end
    W -- caminho --> L
    L -- textura --> C
    L -- imagem orientada --> E
    E -- "TextBox[]" --> O
    O -- "image_to_widget()" --> C
```

O carregador entrega a textura ao canvas assim que a imagem é decodificada; o OCR recebe essa mesma imagem já orientada, só depois do primeiro frame ou quando o utilizador ativa o modo texto. O overlay converte as caixas para o ecrã usando apenas as transformações do canvas.

### Contrato de dados do OCR

O motor devolve uma lista de `TextBox` em coordenadas de pixel da imagem já orientada, nunca em coordenadas de ecrã.

```python
@dataclass(frozen=True)
class TextBox:
    text: str                 # uma palavra
    x: float                  # retângulo envolvente, pixels da imagem
    y: float
    w: float
    h: float
    quad: tuple[tuple[float, float], ...]  # 4 cantos, para texto inclinado
    block: int                # ordem de leitura: bloco → linha → palavra
    line: int
    word: int
    confidence: float         # 0.0–1.0
```

Equivalente em Rust: `struct TextBox { text: String, x: f32, y: f32, w: f32, h: f32, quad: [(f32, f32); 4], block: u32, line: u32, word: u32, confidence: f32 }`.

Regras do contrato:

- A ordem da lista é a ordem de leitura; a seleção e a cópia dependem dela.
- Com Tesseract, `block`, `line` e `word` vêm diretamente da saída TSV (`block_num`, `line_num`, `word_num`).
- Palavras com `confidence` abaixo de 0,4 são descartadas pelo motor, não pela interface.
- O pedido leva `(image_id, caminho)`; a resposta repete o `image_id` para a janela ignorar resultados obsoletos.

## Regras de ouro na fase Python

Cada regra existe para que o código Python tenha um equivalente direto em gtk4-rs.

1. **Imagens só via GDK, nunca na thread da UI.** Nada de Pillow ou OpenCV na interface. Usar `Gdk.Texture.new_from_filename()` (Rust: `gdk::Texture::from_filename()`), mas chamá-lo numa thread de trabalho e entregar a textura com `GLib.idle_add()`: decodificar um JPEG de 12 MP bloqueia a janela durante dezenas de milissegundos.
2. **O canvas é um widget próprio, não um `Gtk.Picture`.** `Gtk.Picture` só escala para caber; não faz zoom nem arrasto. Criar `OpticCanvas(Gtk.Widget)` que desenha a textura em `do_snapshot()` com uma matriz de transformação (escala + deslocamento). Em Rust é um `glib::subclass` com o mesmo método.
3. **Uma única fonte de verdade para coordenadas.** O canvas expõe `image_to_widget()` e `widget_to_image()`. O overlay OCR usa só estas funções; nunca recalcula o zoom por conta própria. É isto que garante que os retângulos acompanham o zoom e o redimensionamento.
4. **Motor de OCR isolado atrás de uma interface.** O resto da aplicação só conhece `OcrEngine.recognize(caminho) -> list[TextBox]` (ver contrato abaixo). Tesseract ou RapidOCR ficam em módulos separados que implementam essa interface.
5. **Arranque em duas fases.** A imagem aparece primeiro; o módulo de OCR nem sequer é importado até o primeiro frame estar desenhado ou o utilizador ativar o modo texto. Em Python, importar o motor de OCR ou o `onnxruntime` no topo do ficheiro anula a meta de arranque.
6. **Threads com regras claras.** O trabalho pesado corre em `threading.Thread` (Rust: `gio::spawn_blocking` ou `std::thread`); só a thread principal toca em widgets. Cada pedido de OCR leva um identificador de imagem, e resultados de uma imagem que já não está aberta são descartados.
7. **Estado em objetos simples.** Usar `dataclasses` imutáveis para `TextBox` e para o estado do visualizador. Mapeiam diretamente para `struct` em Rust.

## Estrutura do repositório

A estrutura segue o padrão das apps GNOME e já reserva o lugar do código Rust, para que a Fase 4 não mexa em `data/`. ID da aplicação: `io.github.mr0xff.Optic`.

```
optic/
├── meson.build                 # projeto raiz; opção -Dimpl=python|rust
├── meson_options.txt
├── data/                       # partilhado pelas duas implementações
│   ├── ui/
│   │   ├── window.blp
│   │   └── shortcuts.blp
│   ├── optic.gresource.xml
│   ├── io.github.mr0xff.Optic.desktop.in     # MimeType=image/jpeg;image/png;...
│   ├── io.github.mr0xff.Optic.metainfo.xml.in
│   ├── io.github.mr0xff.Optic.gschema.xml    # preferências (motor OCR, idioma)
│   ├── icons/
│   └── meson.build
├── src/                        # Fases 1–3 (Python)
│   ├── optic.in                # script de arranque gerado pelo Meson
│   ├── main.py                 # Adw.Application
│   ├── window.py               # shell + navegação na pasta
│   ├── canvas.py               # OpticCanvas: textura, zoom, arrasto, transformações
│   ├── ocr_overlay.py          # desenho das caixas, seleção, clipboard
│   ├── ocr/
│   │   ├── engine.py           # interface OcrEngine + TextBox
│   │   ├── tesseract.py
│   │   └── rapid.py
│   └── meson.build
├── rust/                       # Fase 4
│   ├── Cargo.toml
│   ├── src/                    # main.rs, window.rs, canvas.rs, ocr_overlay.rs, ocr/; v2: edit.rs, crop_overlay.rs, export.rs
│   └── meson.build             # custom_target que chama o cargo
├── tests/
│   ├── fixtures/               # imagens com texto conhecido + .json esperado
│   └── test_ocr_engine.py
├── debian/                     # Fase 5: control, rules, changelog, copyright
└── README.md
```

Os `tests/fixtures` servem as duas fases: o mesmo conjunto de imagens e de resultados esperados valida o motor Python e o motor Rust.

## Roadmap

Cada fase só fecha quando todos os critérios de conclusão passam; a seguinte começa numa branch nova.

1. **Fase 1 — Visualizador base (Python).** Janela Libadwaita que abre a imagem passada por argumento, com zoom e navegação na pasta.
   - [x] `optic foto.jpg` mostra a imagem com a orientação EXIF correta
   - [x] Zoom por roda + Ctrl, pinça no touchpad, teclas `+`/`-`/`0`; arrasto quando a imagem excede a janela
   - [x] Setas e deslizar mudam para a imagem anterior/seguinte, ordenadas por nome natural
   - [x] Tempo até ao primeiro frame medido e registado no README
2. **Fase 2 — Deteção e desenho (Python).** OCR em segundo plano e caixas desenhadas por cima da imagem.
   - [x] Botão e atalho (`Ctrl+T`) ativam o modo texto; o OCR só é carregado nesse momento ou após o primeiro frame
   - [x] Caixas alinhadas com o texto em qualquer nível de zoom e tamanho de janela
   - [x] Fazer zoom durante o OCR não perde frames
   - [x] Resultados guardados em cache por imagem (caminho + mtime)
   - [x] Testes do motor passam contra `tests/fixtures`
3. **Fase 3 — Interação estilo Fotos do Windows (Python).** Seleção de texto por clique e arrasto.
   - [x] Cursor `text` sobre palavras; clique e arrasto selecionam por ordem de leitura (bloco → linha → palavra)
   - [x] Duplo clique seleciona a palavra, triplo clique a linha
   - [x] Destaque com a cor de acento do sistema; `Ctrl+A` e `Ctrl+C` funcionam
   - [x] Texto copiado mantém quebras de linha e parágrafos
   - [x] Menu de contexto: Copiar, Copiar tudo, Selecionar tudo
4. **Fase 4 — Migração para Rust.** Projeto Cargo com `gtk4` e `libadwaita` a usar os mesmos `.ui`, portado módulo a módulo: `ocr` → `canvas` → `ocr_overlay` → `window`.
   - [x] Os mesmos testes de fixtures passam no motor Rust
   - [ ] Paridade funcional com a versão Python (lista de verificação das Fases 1–3)
   - [ ] Primeiro frame ≤ 150 ms medido em hardware de referência (i5-6500/HD 530: ~230 ms; uma janela Adwaita vazia já demora ~195 ms, ver README)
5. **Fase 5 — Empacotamento Debian.** Pacote `.deb` instalável e Optic disponível como app predefinida para imagens.
   - [x] `dpkg-buildpackage` gera o pacote sem avisos do `lintian` de severidade erro (`build-aux/make-deb.sh`)
   - [x] `.desktop` declara `image/jpeg`, `image/png`, `image/webp`, `image/gif`, `image/tiff`, `image/bmp`
   - [x] `desktop-file-validate` e `appstreamcli validate` passam
   - [x] Optic aparece em Definições → Aplicações predefinidas e `xdg-mime default` funciona (registado para os 6 tipos segundo `gio mime`; `xdg-mime default` testado numa configuração à parte)

## v2 — Recorte e rotação (plano)

A v2 acrescenta um editor com recorte, rotação, espelho e endireitar, no estilo do editor do Fotos do Windows (referência: `artefacts/recorte-de-imagem.png`). O editor nunca altera o original sem confirmação: por omissão guarda uma cópia.

**Âmbito v2:** rodar 90° para a esquerda e para a direita, espelhar na horizontal e na vertical, endireitar com um ângulo livre (−45° a 45°), recortar à mão ou com proporção fixa, anular e refazer, e guardar como cópia ou substituir o original.

**Fora de âmbito (v2):** remover objetos (`artefacts/fallback-de-loading.png`; exige um modelo de *inpainting*, ver decisões), melhorar/filtros/estilos, proporções de redes sociais, edição em lote.

A v2 é desenvolvida só em Rust. A implementação Python fica congelada na v1 (ver decisões em aberto); o modelo de edição é puro e testável, como `selection.rs`.

### Interação

| Ação | Teclado | Rato / touchpad |
| --- | --- | --- |
| Abrir o editor | `Ctrl+E` | Botão "Editar" na barra superior |
| Rodar 90° (direita / esquerda) | `Ctrl+R` / `Ctrl+Shift+R` | Botões no painel |
| Espelhar (horizontal / vertical) | — | Botões no painel |
| Endireitar | `[` / `]` (±0,5°) | Deslizador −45°…45°, com grelha de terços durante o arrasto |
| Recortar | Setas movem a área; `Shift`+setas redimensionam | Arrastar as 8 pegas ou o interior da área |
| Proporção | — | Grelha: Livre, Original, Quadrado, 4:3, 3:2, 16:9, 5:4 e botão para trocar vertical/horizontal |
| Anular / refazer | `Ctrl+Z` / `Ctrl+Shift+Z` | Botões na barra |
| Repor / cancelar / guardar | — / `Escape` / `Ctrl+S` | "Repor", "Cancelar", botão dividido "Guardar cópia ▾ Substituir original" |

O painel lateral usa `Adw.OverlaySplitView` (fica por baixo da imagem em janelas estreitas) e é definido em `data/ui/editor.blp`. O modo texto é desligado ao entrar no editor.

### Arquitetura

```mermaid
flowchart LR
    E["EditState (edit.rs)<br/>estado imutável + geometria pura"] -- "matriz e recorte" --> C["OpticCanvas<br/>image_to_widget() inclui a edição"]
    E --> K["CropOverlay (crop_overlay.rs)<br/>pegas, véu, grelha"]
    K -- "novo EditState" --> E
    E -- "pedido (caminho, EditState)" --> X["Exportador (thread)<br/>cairo + GdkPixbuf + gexiv2"]
    X -- "caminho guardado ou erro" --> W["Janela"]
```

Regras, na continuação das regras de ouro:

1. **Edição não destrutiva até guardar.** Editar só cria um novo `EditState`; a textura original não muda. A pré-visualização é uma transformação no `snapshot()` do canvas, por isso rodar ou endireitar é imediato mesmo em 12 MP.
2. **Uma única fonte de verdade para coordenadas (regra 3, alargada).** O canvas compõe orientação EXIF → edição → zoom/deslocamento. O `CropOverlay` usa só `image_to_widget()`/`widget_to_image()` e as funções de `edit.rs`; nunca calcula ângulos por conta própria.
3. **Geometria pura em `edit.rs`.** Sem GTK, com testes numéricos: composição da matriz, limites do recorte, maior retângulo inscrito, proporções.
4. **Exportação fora da thread da UI.** Lê o original em resolução total, aplica EXIF + edição com cairo e grava com o GdkPixbuf. Escreve num ficheiro temporário e faz `rename` no fim (nunca deixa um original meio escrito); pode ser cancelada.

### Modelo de edição

```rust
struct EditState {
    quarter_turns: u8,       // 0–3, rotação de 90° no sentido horário
    flip_h: bool,            // espelho aplicado depois da rotação de 90°
    flip_v: bool,
    straighten_deg: f32,     // −45..=45, em torno do centro
    crop: Rect,              // no espaço final (já rodado), pixels da imagem orientada
    aspect: Aspect,          // Free | Original | Ratio(w, h)
}
```

- Ordem das transformações: orientação EXIF (já existente) → `quarter_turns` → espelhos → `straighten_deg`. O tamanho final é o do `crop`, em pixels da imagem de origem (sem reamostrar quando o ângulo é 0).
- O recorte tem de ficar sempre dentro da imagem rodada. Ao endireitar, o recorte encolhe em torno do centro para o maior retângulo inscrito com a mesma proporção (solução fechada; testada contra uma pesquisa numérica).
- Mudar de proporção centra o maior recorte possível com essa proporção dentro do recorte atual.
- O histórico de anular/refazer é uma pilha de `EditState`; um arrasto conta como um único passo.

### Metas v2

| Meta | Alvo | Como medir |
| --- | --- | --- |
| Abrir o editor | ≤ 100 ms | Do atalho ao primeiro frame com o painel |
| Arrastar pegas e o deslizador de endireitar | 0 frames > 25 ms | `anim` do `rust/examples/harness.rs` |
| Exportar uma foto de 12 MP (JPEG, com endireitar) | ≤ 1,5 s | Tempo do exportador, fora da thread da UI |
| Interface durante a exportação | 0 frames perdidos | Zoom enquanto exporta |
| Memória adicional no editor | ≤ 100 MB acima do visualizador | RSS em `/proc/<pid>/status` |

### Fases da v2

Mantêm-se as regras do Roadmap: cada fase fecha quando todos os critérios passam e começa numa branch nova.

6. **Fase 6 — Modelo de edição e pré-visualização.** `edit.rs` e o canvas a aplicar a edição.
   - [x] `edit.rs` com testes: as 8 combinações de rotação 90° e espelho, endireitar, maior retângulo inscrito, proporções e limites do recorte
   - [x] O canvas mostra a imagem editada; `image_to_widget()`/`widget_to_image()` incluem a edição e continuam a ser inversas uma da outra (teste de ida e volta)
   - [x] Rodar e espelhar com a imagem ampliada mantêm o ponto central visível (exato sem limites; com zoom, o `clamp_offsets` só o desloca o necessário para não mostrar margens vazias)
7. **Fase 7 — Editor de recorte e rotação.** Interface do editor e `CropOverlay`.
   - [ ] `Ctrl+E` abre o editor com o painel de `editor.blp`; `Escape` cancela e `Ctrl+Z`/`Ctrl+Shift+Z` funcionam
   - [ ] Pegas, arrasto do interior, grelha de terços e véu fora do recorte, também em imagens com EXIF 6 e endireitadas
   - [ ] Proporções e troca vertical/horizontal; o recorte nunca sai da imagem
   - [ ] Metas de abertura e de arrasto cumpridas
8. **Fase 8 — Exportação.** Guardar o resultado.
   - [ ] "Guardar cópia" grava `nome (editada).ext` ao lado do original; "Substituir original" pede confirmação (`Adw.AlertDialog`) e é atómico
   - [ ] JPEG (qualidade 92), PNG e WebP no formato de origem; outros formatos gravam PNG
   - [ ] Metadados preservados segundo a decisão em aberto, com orientação EXIF = 1 e dimensões atualizadas
   - [ ] Testes com fixtures: tamanho do resultado e amostras de pixels para cada combinação, incluindo a fixture EXIF 6
   - [ ] Metas de exportação e de interface durante a exportação cumpridas
9. **Fase 9 — Versão 0.2.0.** Documentação e pacote.
   - [ ] README, página de manual, atalhos (`shortcuts.blp`) e metainfo (nova release e captura do editor) atualizados
   - [ ] `build-aux/make-deb.sh` gera o pacote 0.2.0 sem erros nem avisos do `lintian`

### Riscos da v2

| Risco | Impacto | Mitigação |
| --- | --- | --- |
| Substituir o original por engano | Perda de dados do utilizador | Cópia por omissão; confirmação ao substituir; escrita num temporário + `rename` |
| Reencodificar JPEG perde qualidade | Rotações de 90° degradam a foto | Qualidade 92; avaliar `jpegtran` (sem perdas) para rotação/espelho/recorte alinhados a blocos de 8 px |
| Metadados perdidos (data, câmara, GPS) | A cópia deixa de aparecer na data certa em galerias | `gexiv2` para copiar o EXIF, com orientação = 1 e novas dimensões (decisão em aberto) |
| Endireitar desfoca | Resultado pior do que o original | Reamostrar só quando o ângulo ≠ 0, com o filtro `BEST` do cairo |
| Imagens muito grandes (> 40 MP) | Memória do exportador | Superfície cairo só do tamanho do recorte; avisar acima de um limite |
| Pré-visualização e exportação divergem | O ficheiro gravado não é o que se viu | A mesma matriz de `edit.rs` serve o canvas e o exportador; teste que compara as duas |

**Decisões em aberto (v2)**

- [x] Implementação Python: congelada na v1; a v2 é só em Rust
- [ ] Metadados ao guardar: preservar com `gexiv2` (recomendado; acrescenta `libgexiv2-2` às dependências) ou descartar
- [ ] Rotação sem perdas com `jpegtran` (`libjpeg-turbo-progs`) quando só há rotação/espelho/recorte alinhado
- [ ] Remover objetos: fica para uma v3 com um modelo de *inpainting* local (ex.: LaMa em ONNX), sujeito à licença e ao tamanho do modelo

## Riscos e decisões em aberto

O maior risco técnico é a orientação EXIF: se a imagem mostrada e a imagem enviada ao OCR não tiverem a mesma orientação, todas as caixas ficam no sítio errado.

| Risco | Impacto | Mitigação |
| --- | --- | --- |
| `Gdk.Texture` não aplica a orientação EXIF | Fotos de telemóvel aparecem rodadas; caixas desalinhadas | Ler a orientação (GdkPixbuf `get_option('orientation')` ou glycin) e aplicá-la como transformação no canvas; enviar ao OCR a imagem já orientada e guardar caixas em coordenadas orientadas |
| RapidOCR devolve caixas por linha, não por palavra | Seleção por palavra impossível sem trabalho extra | Começar com Tesseract; para RapidOCR, dividir a linha em palavras proporcionalmente à largura dos caracteres |
| Texto inclinado ou rodado | Retângulos alinhados aos eixos tapam texto vizinho | Guardar o polígono de 4 pontos no `TextBox`; desenhar o polígono, não o retângulo |
| Imagens muito grandes (> 40 MP) | Memória e tempo de upload para a GPU | Limitar o OCR a uma versão reduzida e escalar as caixas de volta; avaliar glycin, que faz decodificação em mosaicos |
| Meta de 150 ms em Python | Meta falhada na fase de protótipo | Metas separadas por fase (ver Visão e metas) |
| Licenças | Pacote Debian rejeitado ou com dependências não livres | Tesseract é Apache-2.0; modelos ONNX do RapidOCR são PaddleOCR (Apache-2.0), mas confirmar antes de os incluir no pacote |

**Decisões em aberto**

- [x] ID da aplicação: `io.github.mr0xff.Optic`
- [ ] Motor OCR por omissão: Tesseract (recomendado) ou RapidOCR
- [ ] Idiomas por omissão do Tesseract (`por+eng`?)
- [x] Licença do projeto: GPL-3.0-or-later
- [ ] Suportar formatos extra (HEIC, AVIF, RAW) na v1 ou depois
- [ ] Hardware de referência e metas Rust de arranque/memória: no i5-6500/HD 530 o mínimo de uma janela Adwaita vazia (~195 ms, ~123 MB RSS) já excede 150 ms / 120 MB

## Ambiente de desenvolvimento no Debian

Fases 1–3 (Python) — tudo vem dos repositórios do Debian, sem `pip`:

```bash
sudo apt update && sudo apt install -y \
  python3-gi python3-gi-cairo gir1.2-gtk-4.0 gir1.2-adw-1 \
  blueprint-compiler meson ninja-build \
  tesseract-ocr tesseract-ocr-por tesseract-ocr-eng \
  desktop-file-utils appstream gettext
```

Verificação rápida:

```bash
python3 -c "import gi; gi.require_version('Gtk','4.0'); gi.require_version('Adw','1'); from gi.repository import Gtk, Adw; print(Gtk.get_minor_version(), Adw.get_minor_version())"
tesseract --list-langs   # deve listar por e eng
```

Fase 4 (Rust) — acrescentar as bibliotecas de desenvolvimento e o Cargo:

```bash
sudo apt install -y libgtk-4-dev libadwaita-1-dev libtesseract-dev libleptonica-dev cargo
```

Se as versões recentes de `gtk4-rs` exigirem um Rust mais novo do que o do Debian, instalar via `rustup` em vez de `cargo` do apt.

Fase 5 (empacotamento): `sudo apt install -y debhelper devscripts lintian`.

O RapidOCR (opção B) não está no Debian; se for usado, instalar num ambiente virtual com acesso aos pacotes do sistema: `python3 -m venv --system-site-packages .venv && .venv/bin/pip install rapidocr onnxruntime`.

## Fluxo de trabalho Git

Nenhuma alteração de código é commitada diretamente na `main`: todo o trabalho acontece numa branch separada e entra na `main` por merge ou pull request.

| Fase | Branch |
| --- | --- |
| 1 | `feat/fase-1-visualizador` |
| 2 | `feat/fase-2-ocr-overlay` |
| 3 | `feat/fase-3-selecao-texto` |
| 4 | `feat/fase-4-rust` (sub-branches por módulo, ex.: `feat/rust-ocr`) |
| 5 | `feat/fase-5-debian` |
| 6 | `feat/fase-6-modelo-edicao` |
| 7 | `feat/fase-7-editor` |
| 8 | `feat/fase-8-exportacao` |
| 9 | `feat/fase-9-v0.2` |
| Correções e documentação | `fix/<assunto>`, `docs/<assunto>` |

Uma fase só é integrada na `main` quando a sua lista de critérios no Roadmap está toda marcada. Mensagens de commit no formato Conventional Commits (`feat:`, `fix:`, `docs:`) para gerar o `debian/changelog` mais tarde.