# Plano de empacotamento — Flatpak e KDE Plasma

19 de dezembro de 2026 · Estado: **plano para o futuro**, nada disto está implementado.

O Optic é distribuído hoje como `.deb` para o Debian 13 (Fase 5). Este documento planeia dois alvos seguintes: um **Flatpak** publicado no Flathub, que serve qualquer distribuição, e a **integração com o KDE Plasma**, para que o Optic funcione bem como visualizador predefinido num ambiente que não é o GNOME. Uma versão Qt/Kirigami do Optic fica fora de âmbito (ver [decisões](#decisões-em-aberto)).

O Flatpak vem primeiro porque é também o caminho mais simples para as distribuições KDE: o KDE neon e o Kubuntu 24.04 trazem um GTK anterior ao 4.18 e não conseguem instalar o `.deb`, mas o Discover instala apps do Flathub.

## Metas

| Meta | Alvo | Como medir |
| --- | --- | --- |
| Primeiro frame no Flatpak | ≤ 30 ms acima do `.deb` no mesmo hardware | `optic::mark` do arranque, `flatpak run` contra o binário do `.deb` (i5-6500/HD 530) |
| OCR no Flatpak | Mesmos resultados que o `.deb` | `rust/tests/fixtures.rs` dentro do sandbox (`flatpak-builder --run`) |
| Tamanho do download (sem runtime) | ≤ 30 MB | `flatpak info --show-size`, com os dados `por` e `eng` incluídos |
| Funcionalidades no sandbox | 100% das do `.deb` | Lista de verificação das Fases 1–3 e 6–8, na sessão GNOME e na sessão Plasma |
| Validação do Flathub | Sem erros | `flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest …` e `… repo repo` |

## Parte 1 — Flatpak

### O que muda em relação ao `.deb`

O código Rust quase não precisa de mudar: o Meson já instala tudo por baixo de um prefixo (`/app` no Flatpak) e o binário encontra o GResource e o esquema GSettings através de `PKGDATADIR`. As diferenças estão nas dependências que o runtime não traz e no acesso aos ficheiros.

| Peça | `.deb` (hoje) | Flatpak |
| --- | --- | --- |
| GTK e Libadwaita | Pacotes do Debian (4.18 / 1.7) | Runtime `org.gnome.Platform` ≥ 48 (GTK ≥ 4.18, Adwaita ≥ 1.7) |
| Rust | `cargo` do Debian, crates em `rust/vendor` no tarball | Extensão `org.freedesktop.Sdk.Extension.rust-stable`; crates descritas em `cargo-sources.json` (gerado do `Cargo.lock`) |
| Blueprint | `blueprint-compiler` do Debian | Módulo no manifesto, se o SDK GNOME da versão escolhida não o trouxer |
| gexiv2 / exiv2 | `libgexiv2-dev` | Verificar se o runtime as inclui; senão, módulos `exiv2` (CMake) e `gexiv2` (Meson) com a versão que a crate `rexiv2` 0.10 espera |
| Tesseract | `Recommends: tesseract-ocr…`, procurado no `PATH` | Módulos `leptonica` e `tesseract` dentro da app; o `PATH` do sandbox já inclui `/app/bin` |
| Dados de idioma | `tesseract-ocr-por`, `tesseract-ocr-eng` | `por` e `eng` (`tessdata_fast`) em `/app/share/tessdata`; outros idiomas por extensão (ver abaixo) |
| `nice` | coreutils | Já existe no runtime |
| Cache de OCR | `~/.cache/optic/ocr` | `~/.var/app/io.github.mr0xff.Optic/cache/optic/ocr`, sem mudanças no código |
| GSettings | dconf | Backend *keyfile* do sandbox; o esquema em `/app/share/glib-2.0/schemas` |

### Acesso aos ficheiros

É a decisão central do Flatpak. O Optic não abre só o ficheiro pedido: navega pela pasta, renomeia a imagem (`F2`), grava `nome (editada).ext` ao lado do original e substitui o original de forma atómica (temporário + `rename`). O portal de documentos dá acesso apenas ao ficheiro escolhido, o que partiria a navegação, o renomear e o "Guardar cópia".

| Opção | Navegação na pasta | Guardar ao lado / renomear | Aceitação no Flathub |
| --- | --- | --- | --- |
| A. Só portais (`FileDialog`, ficheiros passados pelo portal de documentos) | Não | Não | Sem objeções |
| B. `--filesystem=xdg-pictures` + portais para o resto | Só em Imagens | Só em Imagens | Sem objeções |
| C. `--filesystem=home` + `/media` e `/run/media` | Sim | Sim | Aceite com justificação (visualizadores de imagens costumam precisar dela) |
| D. `--filesystem=host` | Sim | Sim | Mais difícil de justificar |

**Recomendação: C**, justificada no pedido ao Flathub pela navegação na pasta e pela gravação ao lado do original. Se o Flathub recusar, a alternativa é B mais um botão "Abrir pasta" (`gtk::FileDialog::select_folder`, que pelo portal dá acesso à pasta inteira).

Pontos a verificar no sandbox:

- `renameat2(RENAME_NOREPLACE)` (`rust/src/rename.rs`) e o `rename` atómico da exportação (`rust/src/export.rs`) funcionam nas montagens do Flatpak; quando um ficheiro chega pelo portal de documentos (FUSE), o renomear deve falhar com uma mensagem clara, não substituir outro ficheiro.
- Abrir pela linha de comando ou pelo gestor de ficheiros (`Exec=optic %U` reescrito pelo Flatpak) com um caminho fora de `home`.
- `gexiv2` grava num temporário e faz `rename`: confirmar que as permissões do original se mantêm.

### Tesseract e idiomas

O Tesseract fica dentro da app (é Apache-2.0, como a Leptonica é BSD-2). Para os idiomas:

- `por` e `eng` vêm na app, a partir de `tessdata_fast` (~4 MB cada), alinhados com o valor por omissão `por+eng` do GSettings.
- Outros idiomas: um ponto de extensão `io.github.mr0xff.Optic.Tessdata` (`/app/share/tessdata/extra`, `subdirectories: true`, `no-autodownload: true`), com uma extensão por idioma. Fica para depois da primeira publicação.
- `TESSDATA_PREFIX` definido em `finish-args` (`--env=TESSDATA_PREFIX=/app/share/tessdata`) ou por um *wrapper*; se houver extensões, o motor tem de indicar também a pasta `extra` (`--tessdata-dir`).
- A mensagem de erro de `rust/src/ocr/tesseract.rs` ("apt install tesseract-ocr") não faz sentido no Flatpak: detetar `/.flatpak-info` e mostrar outro texto, ou torná-la neutra.

### Manifesto

Fica em `build-aux/flatpak/io.github.mr0xff.Optic.json`, com um gerador de fontes Cargo em `build-aux/flatpak/cargo-sources.json`. Esboço, **não testado**:

```json
{
  "id": "io.github.mr0xff.Optic",
  "runtime": "org.gnome.Platform",
  "runtime-version": "<versão estável atual, ≥ 48>",
  "sdk": "org.gnome.Sdk",
  "sdk-extensions": ["org.freedesktop.Sdk.Extension.rust-stable"],
  "command": "optic",
  "finish-args": [
    "--share=ipc",
    "--socket=wayland",
    "--socket=fallback-x11",
    "--device=dri",
    "--filesystem=home",
    "--filesystem=/media",
    "--filesystem=/run/media",
    "--env=TESSDATA_PREFIX=/app/share/tessdata"
  ],
  "build-options": {
    "append-path": "/usr/lib/sdk/rust-stable/bin",
    "env": { "CARGO_HOME": "/run/build/optic/cargo", "CARGO_NET_OFFLINE": "true" }
  },
  "cleanup": ["/include", "/lib/pkgconfig", "/share/man", "*.a", "*.la"],
  "modules": [
    "build-aux/flatpak/blueprint-compiler.json (se o SDK não o trouxer)",
    "build-aux/flatpak/exiv2-gexiv2.json (se o runtime não as trouxer)",
    { "name": "leptonica", "buildsystem": "cmake-ninja", "sources": ["<tarball com sha256>"] },
    { "name": "tesseract", "buildsystem": "cmake-ninja", "sources": ["<tarball com sha256>"] },
    { "name": "tessdata", "buildsystem": "simple", "sources": ["por.traineddata", "eng.traineddata"] },
    {
      "name": "optic",
      "buildsystem": "meson",
      "sources": [{ "type": "dir", "path": "../.." }, "cargo-sources.json"]
    }
  ]
}
```

Notas:

- Para o Flathub, a fonte do módulo `optic` é a tag no GitHub (`type: git` com `tag` e `commit`) em vez de `dir`.
- O `rust/meson.build` chama `cargo build` sem `--offline`; com `CARGO_NET_OFFLINE` e as fontes do `cargo-sources.json` não é preciso mudá-lo. Em alternativa, usar o tarball do `meson dist`, que já leva `rust/vendor`.
- O binário chama-se `optic` e o ícone, o `.desktop` e o metainfo já usam o ID da app como nome, como o Flatpak exige para os exportar.
- Um manifesto `io.github.mr0xff.Optic.Devel.json` (ID com `.Devel`, ícone distinto) permite ter a versão de desenvolvimento instalada ao lado da estável; opcional.

### Flathub

- ID `io.github.mr0xff.Optic`: o Flathub verifica a posse do repositório `github.com/mr0xff/optic`.
- Metainfo: já tem capturas, `branding`, `content_rating` e `developer`; falta uma `<release>` por versão com descrição, capturas do editor, e `<requires>`/`<supports>` de ecrã e teclado/rato.
- Permissões: a justificação de `--filesystem=home` vai no PR de submissão.
- CI: `flatpak/flatpak-github-actions` constrói o Flatpak a cada PR e publica o bundle como artefacto; o `flatpak-builder-lint` corre no mesmo trabalho.

### Fase F1 — Flatpak local

Branch `feat/flatpak`.

- [ ] Manifesto em `build-aux/flatpak/` e `cargo-sources.json` gerado com `flatpak-cargo-generator.py` (script em `build-aux/` para o regenerar quando o `Cargo.lock` muda)
- [ ] `flatpak-builder --user --install` constrói sem rede depois de descarregar as fontes
- [ ] Tesseract com `por` e `eng` dentro da app; `rust/tests/fixtures.rs` passa no sandbox
- [ ] Navegação na pasta, renomear, "Guardar cópia", "Substituir original" e copiar para a área de transferência funcionam em `home` e num disco externo em `/run/media`
- [ ] Mensagem de "Tesseract em falta" adequada ao Flatpak
- [ ] Primeiro frame e memória medidos e registados em `docs/medicoes.md` ao lado dos números do `.deb`
- [ ] `flatpak-builder-lint` sem erros no manifesto e no repositório

### Fase F2 — Publicação no Flathub

Branch `chore/flathub` (o manifesto final vive no repositório `flathub/io.github.mr0xff.Optic`).

- [ ] Metainfo com release, capturas do editor e `<requires>`/`<supports>`
- [ ] Fonte `git` com tag e commit; PR de submissão aberto com a justificação das permissões
- [ ] Workflow do GitHub Actions a construir o Flatpak em cada PR
- [ ] Optic instalável pelo GNOME Software e pelo Discover
- [ ] README com instruções de instalação pelo Flathub

## Parte 2 — KDE Plasma

O objetivo é o Optic GTK/Libadwaita funcionar bem no Plasma 6, não parecer uma app KDE. A Libadwaita ignora temas GTK de propósito, por isso o Optic mantém o aspeto GNOME no Plasma; isso é aceite.

### Canais de distribuição em sistemas KDE

| Sistema | Canal | Estado |
| --- | --- | --- |
| Debian 13 com Plasma | `.deb` atual | Já funciona; falta testar a integração (abaixo) |
| KDE neon, Kubuntu 24.04 | Flatpak | O GTK 4.14 do Ubuntu 24.04 não chega para o `.deb` |
| Kubuntu ≥ 25.04 | `.deb` ou Flatpak | GTK ≥ 4.18; testar o `.deb` do Debian ou reconstruí-lo |
| Fedora KDE, openSUSE, Arch | Flatpak | Pacotes nativos (RPM, AUR) só se houver procura |

### Integração a verificar

| Área | O que testar no Plasma 6 | Mitigação se falhar |
| --- | --- | --- |
| Ícones simbólicos | Os ícones da interface (`object-rotate-left-symbolic`, `orientation-landscape-symbolic`, `insert-text-symbolic`…) com o tema Breeze ativo e sem `adwaita-icon-theme` instalado | Acrescentar `adwaita-icon-theme` às dependências do `.deb`, ou embutir os ícones usados no GResource (`icons/scalable/actions`). No Flatpak o runtime já os traz |
| Cor de acento | O destaque da seleção de texto (critério da Fase 3) segue a cor de acento do Plasma, que a Libadwaita lê do portal de definições | Confirmar que o `xdg-desktop-portal-kde` instalado expõe `accent-color`; senão, aceitar o azul por omissão |
| Tema claro/escuro | Mudar o esquema de cores global muda o Optic sem o reiniciar | Depende de `color-scheme` no portal KDE |
| Seletor de ficheiros | "Abrir imagem" (`gtk::FileDialog`) mostra o diálogo do KDE no Flatpak; no `.deb` mostra o do GTK | Aceite; opcional forçar o portal (`GDK_DEBUG=portals`) |
| Decorações | Botões da barra de título na ordem configurada no Plasma (`gtk-decoration-layout` via `kde-gtk-config`/portal) | Nenhuma necessária se o `kde-gtk-config` estiver instalado |
| Escala fracionária | 125% e 150% no KWin Wayland: imagem nítida, caixas do OCR e pegas do recorte alinhadas | Bug de `image_to_widget()` se as caixas desalinharem (regra de ouro 3) |
| Gestos | Pinça e deslizar no touchpad, em Wayland e na sessão X11 do Plasma | Na X11, documentar a limitação se o GTK não receber os gestos |
| App predefinida | Definições do sistema → Aplicações → Associações de ficheiros; "Abrir com" no Dolphin; `xdg-mime default` | `.desktop` já declara os 6 tipos; confirmar que `Categories=…;GNOME;` não o esconde dos menus |
| Atalhos | `Ctrl+E`, `Ctrl+T`, `F2`, `[`/`]` não colidem com atalhos globais do Plasma (Spectacle, KRunner) | Documentar conflitos no README |
| Área de transferência | Texto e imagem copiados colam no Klipper, no Kate e no Gwenview | — |

### Extras KDE (opcionais)

- **Menu de serviço do Dolphin** "Copiar texto da imagem": um ficheiro em `share/kio/servicemenus/` que chama `optic --copy-text %f`. Exige uma opção de linha de comando nova que corre o OCR sem abrir a janela e copia o resultado; o motor e o `OcrService` já são independentes da interface.
- **Pacote nativo noutras distribuições**: um `.spec` para o Fedora ou um `PKGBUILD` para o AUR, a partir do tarball do `meson dist` (que já inclui as crates).

### Fase K1 — Integração com o Plasma

Branch `fix/integracao-plasma` (só o que os testes revelarem).

- [ ] Lista de verificação acima corrida no Debian 13 com Plasma 6, sessões Wayland e X11, com o `.deb` e com o Flatpak
- [ ] Ícones visíveis com o Breeze e sem `adwaita-icon-theme`
- [ ] Destaque da seleção com a cor de acento do Plasma
- [ ] Optic definido como visualizador predefinido pelas Definições do sistema e pelo Dolphin
- [ ] Resultados e limitações registados no README (secção "Outros ambientes")

## Riscos

| Risco | Impacto | Mitigação |
| --- | --- | --- |
| Flathub recusa `--filesystem=home` | Navegação na pasta e gravação ao lado do original deixam de funcionar | Opção B com "Abrir pasta" pelo portal; manter o comportamento atual no `.deb` |
| Tesseract e Leptonica aumentam a manutenção do manifesto | Atualizações de segurança atrasadas | Fixar versões com `sha256`; `x-checker-data` para o `flatpak-external-data-checker` abrir PRs automáticos |
| Runtime GNOME mais recente do que o Debian (GTK/Adwaita mais novos) | Diferenças de comportamento entre `.deb` e Flatpak | As features `v4_18`/`v1_7` mantêm-se; o Flatpak corre os mesmos testes e o harness |
| `rexiv2` 0.10 incompatível com a gexiv2 do runtime | Metadados não preservados ou build falha | Módulo próprio com a versão compatível, ou atualizar a crate |
| Ícones em falta fora do GNOME | Botões vazios no Plasma com o `.deb` | Dependência explícita ou ícones no GResource |
| Arranque mais lento no sandbox | Afasta ainda mais a meta de 150 ms | Medir; a diferença vem sobretudo do `bwrap` e da montagem do runtime, não do Optic |

## Decisões em aberto

- [ ] Permissões de ficheiros do Flatpak: `home` (recomendado) ou `xdg-pictures` + portal
- [ ] Idiomas incluídos no Flatpak além de `por` e `eng`, e se os outros vêm por extensões
- [ ] `tessdata_fast` (mais pequeno, recomendado) ou `tessdata_best` (mais preciso, ~3× maior)
- [ ] Manter um manifesto `.Devel` para versões de desenvolvimento
- [ ] Menu de serviço do Dolphin e a opção `--copy-text` (exige trabalho na interface de linha de comando)
- [ ] Versão Qt/Kirigami para o KDE: **não recomendada**. O modelo (`edit.rs`, `selection.rs`, `ocr/`) é puro e permitiria outra interface (por exemplo com `cxx-qt`), mas seria uma segunda aplicação a manter, contra a decisão de não reescrever a interface
