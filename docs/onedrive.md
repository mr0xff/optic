# Plano — OneDrive e ficheiros na nuvem

20 de dezembro de 2026 · Estado: **plano para o futuro**, nada disto está implementado.

O Optic só abre ficheiros locais: `OpticWindow::open_file` recusa qualquer `gio::File` sem caminho ("Só são suportados ficheiros locais"), e o carregador, a navegação na pasta, o EXIF, o OCR, a exportação e o renomear trabalham com `Path` e `std::fs`. Este documento planeia o suporte ao OneDrive com três objetivos. A primeira versão é **só para o OneDrive**; o desenho assenta no GVfs e serve mais tarde outras contas do GNOME, mas essas ficam de fora nesta ronda.

1. **Rapidez.** Abrir fotos do OneDrive pelo GNOME hoje é lento. O Optic passa a ter uma cache local que torna a segunda visita a uma pasta ou foto tão rápida como um ficheiro local.
2. **Alterações sincronizadas.** Tudo o que o Optic grava (guardar cópia, substituir, `Ctrl+R`, renomear) chega ao OneDrive, mesmo sem rede no momento ou com a janela fechada, e nunca sobrescreve uma alteração feita noutro lado.
3. **Aproveitar o que o GNOME já tem.** Sem login próprio nem registo de app na Microsoft: a conta vem das Contas online do GNOME e os ficheiros do GVfs.

**Fora de âmbito:** login próprio na Microsoft, galeria/linha do tempo/álbuns do OneDrive, links de partilha, Cofre Pessoal, quota da conta, operações de ficheiros (copiar, mover, apagar), espelhar o OneDrive inteiro, outras nuvens (Google Drive, Nextcloud e restantes contas do GNOME) nesta primeira versão. O Optic **não é um cliente de sincronização**: guarda o que se abre ou se fixa.

## Metas

| Meta | Alvo | Como medir |
| --- | --- | --- |
| Primeiro frame com uma foto remota já em cache | Igual a um ficheiro local (meta da Fase 4) | `optic::mark`, `optic onedrive://…` com a cache quente |
| Primeiro frame com uma foto remota fora da cache | Janela com miniatura ou spinner ≤ 150 ms; imagem completa = tempo da transferência + ≤ 100 ms | `optic::mark` + registo do `remote` |
| Imagem seguinte numa pasta remota (pré-carregada) | ≤ 100 ms | Mesma medição da navegação local |
| Abrir uma pasta na nuvem já visitada | Grelha visível ≤ 50 ms após o clique | Do clique ao primeiro frame da página |
| Miniaturas visíveis já em cache | ≤ 100 ms | Do primeiro frame da página às miniaturas desenhadas |
| Deslizar uma pasta com 1 000 fotos | 0 frames > 25 ms | `anim` do `rust/examples/harness.rs` |
| Interface durante transferências e envios | 0 frames perdidos | Zoom enquanto transfere/envia |
| Alterações perdidas | 0 | Matar o processo a meio de um envio e voltar a abrir |
| Alterações remotas sobrescritas | 0 | Teste de conflito com etag alterado |

## Princípios

1. **O GVfs transporta, o Optic memoriza.** Listar, transferir, enviar e renomear passam pelo GVfs (`onedrive://`). A memória entre sessões — metadados, miniaturas, conteúdo, fila de envio — é do Optic.
2. **A cadeia atual continua a receber caminhos locais.** Uma foto remota é transferida para a cache e o carregador, o EXIF, o OCR (`tesseract` precisa de um ficheiro) e o exportador recebem esse caminho. As regras de ouro 1, 3 e 4 ficam intactas.
3. **Uma pasta sincronizada local ganha sempre.** Se a foto existir numa pasta mantida por um cliente de sincronização (`~/OneDrive` do cliente `onedrive` do Debian, montagem `rclone` de um remoto OneDrive), o Optic abre essa cópia e não usa a própria cache.
4. **Nunca sobrescrever às cegas.** Todo o envio leva o etag de base; se o ficheiro mudou no servidor, o Optic grava ao lado (`nome (conflito AAAA-MM-DD).ext`) e avisa.
5. **Nada de rede no caminho do primeiro frame.** A interface mostra o que está em cache e atualiza quando a rede responde.

## O que o GNOME já dá

Verificado no Debian 13: `gvfs-backends` 1.57.2 (inclui `gvfsd-onedrive`), `gnome-online-accounts` 3.54.5, `libmsgraph` 0.3.3.

| Peça | Uso no Optic |
| --- | --- |
| Contas online (GOA) | Conta e credenciais; estado da conta (ligada, sessão expirada) |
| GVfs `onedrive://` | `enumerate_children`, transferência com `gio::File::copy` (progresso e `Cancellable`), `replace` com etag, `set_display_name`, atributos `etag::value`, `preview::icon` (miniatura gerada pelo servidor), `standard::display-name`, `time::modified`; monitor de pasta (`create_dir_monitor`) |
| `gio::VolumeMonitor` | Deteta as contas OneDrive e reage quando são ligadas ou desligadas (os volumes de outras contas são ignorados na primeira versão) |
| `gio::NetworkMonitor` | Ligação disponível e ligação limitada (`network-metered`) |
| `gio::PowerProfileMonitor` | Menos pré-carregamento no modo de poupança de energia |
| `gtk::RecentManager` | Recentes partilhados com o Ficheiros; fonte de "Recentes na nuvem" |
| Cache de miniaturas freedesktop (`~/.cache/thumbnails/large`) | Partilhada com o Ficheiros (Nautilus), nos dois sentidos |
| `GNotification` | Envios em curso, conflitos e erros, também com a janela fechada |
| `gio::File::query_filesystem_info` (`filesystem::free`, `filesystem::size`) | Espaço livre do disco da cache, que é o limite da cache |
| `GSettings` + janela de Preferências (`Ctrl+,`) | Grupo "Nuvem": margem de espaço livre, janela das fotos novas, pré-carregar em ligação limitada |

O que o GNOME **não** dá: a `libmsgraph` 0.3 não tem a API `delta` do Drive (só a do correio) e o `gvfsd-onedrive` não expõe `filesystem::size`/`filesystem::free`, por isso não há quota nem deteção eficiente de mudanças remotas sem falar diretamente com a Graph (ver [decisões](#decisões-em-aberto)).

**Referência de interface:** o gestor de ficheiros [Files](https://github.com/files-community/Files) (MIT) faz o mesmo no Windows — deteta as pastas dos clientes de sincronização e mostra o estado de cada item (`CloudDriveSyncStatus`) sem sincronizar nada. O modelo de estados abaixo segue o deles; não se copia código nem ícones (o Optic usa os ícones simbólicos do Adwaita).

## Arquitetura

```mermaid
flowchart LR
    subgraph principal["Thread principal (GTK)"]
        H["Ecrã inicial (home.rs)<br/>Na nuvem, fixadas, recentes"]
        P["Pasta na nuvem (cloud_folder.rs)<br/>grelha de pastas e fotos"]
        W["Janela e visualizador (window.rs)"]
    end
    subgraph trabalho["Threads de trabalho"]
        D["Deteção (cloud/detect.rs)<br/>VolumeMonitor + pastas sincronizadas"]
        F["Transferências (cloud/fetch.rs)<br/>listagens, miniaturas, conteúdo"]
        U["Fila de envio (cloud/upload.rs)<br/>replace com etag, novas tentativas"]
    end
    I[("Índice SQLite (cloud/index.rs)<br/>metadados, cache, diário de envios")]
    D --> H
    H -- pasta --> P
    P -- "foto + lista da pasta" --> W
    P -- pedidos --> F
    W -- "caminho remoto" --> F
    F -- "caminho local na cache" --> W
    W -- "edição gravada localmente" --> U
    F <--> I
    U <--> I
```

Módulos novos, sem GTK onde possível (regra 7): `cloud/mod.rs` (tipos e o `enum` de estados, puros e testáveis), `cloud/index.rs`, `cloud/detect.rs`, `cloud/fetch.rs`, `cloud/upload.rs`; interface em `home.rs` + `data/ui/home.blp` e `cloud_folder.rs` + `data/ui/cloud-folder.blp`. Dependência nova: `rusqlite` ligada à `libsqlite3` do sistema (`libsqlite3-dev` no build, `libsqlite3-0` no pacote), pelas escritas atómicas do diário de envios.

### Estados de sincronização

| Estado | Significado | Emblema | Ações |
| --- | --- | --- | --- |
| Só online | Só metadados e miniatura em cache | nuvem | Manter sempre neste dispositivo |
| Neste dispositivo | Conteúdo completo em cache; pode sair quando a cache enche | visto | Libertar espaço · Manter sempre neste dispositivo |
| Sempre neste dispositivo | Fixado; nunca sai da cache | visto cheio | Libertar espaço |
| A enviar | Na fila de envio | setas | Ver envios pendentes |
| Conflito | O ficheiro mudou no servidor; a versão do Optic foi gravada ao lado | aviso | Ver detalhes · Abrir a cópia |
| Erro | O envio falhou após as novas tentativas | erro | Tentar de novo · Ver detalhes |

Para pastas: só online, parcialmente neste dispositivo, toda neste dispositivo, fixada. Uma pasta fixada que ainda não foi aberta mostra "Fixada · transfere ao abrir".

## Cache local

Tudo em `~/.cache/optic/cloud/`, indexado em SQLite. Chave de cada item: conta + ID do item + etag.

1. **Metadados.** Por pasta: ID, nome visível, etag, tamanho, data, tipo, URI da miniatura. Uma pasta já visitada é mostrada a partir do índice e revalidada em segundo plano (`enumerate_children`); a diferença é aplicada ao modelo sem perder a posição de deslocamento.
2. **Miniaturas.** `preview::icon` do servidor, gravada também na cache freedesktop. Só se pedem as das células visíveis da grelha (pedido no `bind`, cancelado no `unbind`), 4 em paralelo.
3. **Conteúdo.** O ficheiro completo. **Sem limite fixo: o limite é o espaço em disco.** A cache cresce enquanto o disco onde está (`~/.cache`) tiver espaço livre acima de uma margem (por omissão 5% do disco, no mínimo 1 GB; GSettings). Abaixo da margem, liberta primeiro o menos usado; ficheiros fixados e ficheiros com envios pendentes nunca saem. Se mesmo assim não houver espaço, deixa de transferir para a cache e mostra a foto só a partir da memória, com um aviso.

**Abrir uma foto remota:** metadados do índice → miniatura (ampliada no canvas, sem OCR) → imagem completa da cache ou da rede, com progresso e cancelável → em segundo plano, um `query_info` confirma o etag e, se mudou, a foto é recarregada.

**Pré-carregamento:** ±2 imagens vizinhas (em vez de 1), duas transferências em paralelo, pausado em ligação limitada e no modo de poupança.

**Fixar uma pasta** ("Manter sempre neste dispositivo") vale para a pasta **e as subpastas**, mas não transfere tudo de uma vez: só fica em cache o que está a ser acedido e o que é recente.

- Fixar marca a árvore no índice; nada é transferido nesse momento.
- Ao abrir uma pasta fixada (ou uma subpasta dela), as fotos dessa pasta são transferidas em segundo plano e passam a "Sempre neste dispositivo". Subpastas nunca abertas ficam só com metadados e miniaturas.
- "Recente" quer dizer duas coisas, e ambas ficam em cache mesmo em subpastas nunca abertas:
  - **Abertas recentemente:** as fotos de "Recentes na nuvem" ficam fixadas enquanto estiverem nos recentes.
  - **Novas:** fotos da árvore fixada criadas ou alteradas nos últimos 30 dias (`time::created`/`time::modified`; janela em GSettings). Com a opção A não há aviso do servidor: as fotos novas são descobertas quando a árvore fixada é revalidada (ao abrir qualquer pasta dela, ao premir "Atualizar" e uma vez por arranque, em segundo plano). A revalidação percorre só metadados, com prioridade baixa, e pausa em ligação limitada.
- O progresso aparece no subtítulo da pasta ("A transferir 34 de 248"); em ligação limitada a transferência espera, salvo se o utilizador a iniciar à mão.
- Desafixar devolve os ficheiros ao estado "Neste dispositivo", e a libertação normal decide quando saem.

**OCR:** a chave da cache atual (`~/.cache/optic/ocr`, por caminho + mtime) passa a usar conta + ID + etag para ficheiros remotos; uma foto que não mudou nunca é reconhecida duas vezes.

## Sincronização

### Do Optic para o OneDrive — fila de envio

1. Cada gravação (guardar cópia, substituir original, `Ctrl+R`, `F2`) é aplicada primeiro à cópia em cache; o utilizador vê o resultado logo.
2. A operação entra no diário SQLite: tipo, conta, ID do item, etag de base, ficheiro local, tentativas.
3. A thread de envio usa `replace` com o etag de base (renomear usa `set_display_name`), com novas tentativas e espera crescente, e retoma quando o `NetworkMonitor` volta a dar ligação.
4. Etag diferente no servidor (`G_IO_ERROR_WRONG_ETAG`): grava `nome (conflito AAAA-MM-DD).ext` ao lado e avisa por notificação; nunca sobrescreve.
5. Fechar a janela com envios pendentes: o processo fica vivo (`gio::Application::hold`) até a fila esvaziar, com uma notificação; se for morto, retoma no arranque seguinte. No Flatpak, pedir o portal Background.

### Do OneDrive para o Optic — mudanças feitas noutro lado

Decisão (**opção A**): revalidar pelo GVfs — o etag ao abrir cada foto, a listagem ao abrir cada pasta e ao premir "Atualizar", e o monitor de pasta se o backend emitir eventos para mudanças remotas (a confirmar no O1). A **opção B** — token OAuth do GOA + API `/delta` da Graph com a `libsoup3` — fica para a fase opcional O5, só se o O1 mostrar que revalidar listagens é lento.

## Interface

### Ecrã inicial

A página `empty` de `window.blp` (hoje um `Adw.StatusPage`) passa a `home`: `ScrolledWindow` → `Adw.Clamp` → caixa vertical com o cabeçalho atual ("Nenhuma imagem aberta", botão "Abrir…") e três `Adw.PreferencesGroup`:

| Grupo | Conteúdo | Fonte |
| --- | --- | --- |
| Na nuvem (sufixo: botão Atualizar) | Uma `Adw.ActionRow` por conta ou pasta sincronizada, com o estado no subtítulo | `cloud/detect.rs` |
| Pastas fixadas | Nome, número de fotos, espaço, estado de envio | Índice SQLite |
| Recentes na nuvem ("Ver tudo") | Uma fila de miniaturas com emblema de estado | `gtk::RecentManager` filtrado por URIs remotos + índice |

Rodapé: "1,4 GB usados neste dispositivo · 38 GB livres · Gerir espaço", que abre um `Adw.PreferencesDialog` (espaço por pasta, margem de espaço livre, "Libertar o que não está fixado").

Estados de uma conta: ligada; a ligar (`Adw.Spinner`, `gio::Volume::mount`); desligada ou sessão expirada ("Inicie sessão novamente" → Definições → Contas online); sem rede ("Sem ligação · 3 pastas disponíveis", com `Adw.Banner` no topo). Sem nenhuma conta, o grupo dá lugar a uma linha "Ligar uma conta na nuvem".

Regras de arranque: com um ficheiro na linha de comando a página inicial não é construída; sem ficheiro, a janela aparece primeiro e os grupos são preenchidos a seguir, a partir do índice local e do monitor de volumes, nunca à espera da rede. O Optic passa a registar no `RecentManager` todas as imagens que abre.

Menu de contexto: conta — Abrir, Atualizar; pasta fixada — Abrir, Libertar espaço, Ver envios pendentes; miniatura recente — Abrir, Manter sempre neste dispositivo, Remover dos recentes.

### Página "Pasta na nuvem"

Uma página de `Adw.NavigationView` por pasta; voltar com o botão, `Alt+←` ou o gesto de deslizar.

- **Barra superior:** voltar; título com o nome da pasta e subtítulo "OneDrive · 248 fotos" (clicar no título mostra um popover com o caminho, para subir vários níveis); botão de alternar "Fixar"; Atualizar; menu (Ordenar por nome/data, Libertar espaço).
- **Conteúdo:** um único `gtk::GridView` (virtualizado; 1 000 fotos sem custo), com as subpastas primeiro e depois as fotos, por ordem natural do nome visível (`folder::sort_natural`). Só se mostram imagens (`IMAGE_SUFFIXES`/`image/*`).
- **Célula:** miniatura quadrada recortada; emblema de estado no canto; células por carregar esbatidas; nome no tooltip e no nome acessível ("praia.jpg, neste dispositivo").
- **Primeira visita:** células-esqueleto e spinner na barra até a listagem chegar.
- **Sem rede:** as fotos que não estão em cache ficam esbatidas com o emblema "nuvem riscada"; abri-las mostra o toast "Disponível quando houver ligação".
- **Pasta sem imagens:** `Adw.StatusPage` "Esta pasta não tem imagens", com as subpastas visíveis.
- **Abrir uma foto (clique ou `Enter`):** o visualizador recebe logo a lista de fotos da pasta, sem nova listagem, e as setas funcionam de imediato. Aparece um botão voltar no visualizador, que regressa à grelha na mesma posição.
- **Não faz:** copiar, mover, apagar, álbuns, pesquisa em várias pastas.

### No visualizador

Ícone e estado de sincronização no subtítulo da `Adw.WindowTitle`; progresso da transferência no lugar da imagem (miniatura ampliada + barra) com Cancelar; `Adw.Banner` quando não há ligação; erros de envio e conflitos como toasts com ação "Ver detalhes".

## Fases

Mantêm-se as regras do Roadmap: cada fase fecha quando todos os critérios passam e começa numa branch nova.

### Fase O1 — Spike e medições · `feat/onedrive-spike`

- [ ] Medir no i5-6500: listar uma pasta com 500 fotos, transferir uma foto de 12 MP, latência e tamanho do `preview::icon`, pela API GIO e pela montagem FUSE
- [ ] Confirmar: `standard::name` é o ID do item e `standard::display-name` o nome visível; o `replace` com etag errado devolve `WRONG_ETAG`; o monitor de pasta emite eventos para mudanças feitas noutro dispositivo
- [ ] Números e conclusões registados neste documento

### Fase O2 — Cache de leitura · `feat/onedrive-leitura`

- [ ] `open_file` aceita `gio::File` remotos; a cadeia atual recebe o caminho na cache
- [ ] Índice SQLite, três níveis de cache, libertação pela margem de espaço livre, pré-carregamento sensível à rede e à energia
- [ ] Fixar pastas com subpastas, transferindo só ao abrir, as fotos abertas recentemente e as fotos novas da árvore fixada
- [ ] Pasta sincronizada local preferida à cache
- [ ] Metas de primeiro frame, imagem seguinte e 0 frames perdidos cumpridas
- [ ] Sem rede, as fotos em cache abrem e as outras mostram uma mensagem clara

### Fase O3 — Ecrã inicial e página "Pasta na nuvem" · `feat/onedrive-navegacao`

- [ ] Ecrã inicial com os três grupos, estados das contas e "Gerir espaço"
- [ ] Página "Pasta na nuvem" com a grelha, emblemas, fixar e voltar ao visualizador
- [ ] Metas de abertura de pasta (≤ 50 ms), miniaturas (≤ 100 ms) e deslizamento (0 frames > 25 ms)
- [ ] Imagens abertas registadas no `RecentManager`

### Fase O4 — Fila de envio · `feat/onedrive-escrita`

- [ ] Guardar cópia, substituir, `Ctrl+R` e `F2` em ficheiros remotos passam pela fila
- [ ] Diário persistente; matar o processo a meio de um envio não perde a alteração
- [ ] Conflito grava ao lado e notifica; nunca sobrescreve
- [ ] Processo vivo até a fila esvaziar, com notificação

### Fase O5 — Opcional: mudanças remotas pela Graph · `feat/onedrive-delta`

- [ ] Só se o O1/O2 mostrarem que revalidar listagens é lento: token do GOA + `/delta` com a `libsoup3`

Depois do O3 e do O4 vem o fecho da 0.3.0: README, página de manual, `shortcuts.blp`, metainfo, pacote e permissões do Flatpak (`--talk-name=org.gtk.vfs.*`, `--filesystem=xdg-run/gvfs`, portal Background; ver [empacotamento-flatpak-kde.md](empacotamento-flatpak-kde.md)). As tarefas estão no [plano de ação](#plano-de-ação).

## Plano de ação

As fases acima dizem *quando* uma fase fecha; esta secção diz *o que fazer*, por ordem, e em que ficheiros. Cada tarefa é um commit (`feat:`, `fix:`, `test:`, `docs:`); cada fase é um PR para a `main`. Antes de começar qualquer tarefa: `git fetch origin main:main` e criar a branch da fase a partir da `main` atualizada.

### Ordem e dependências

```mermaid
flowchart LR
    F9["Fase 9 — 0.2.0<br/>(fechar antes)"] --> O2
    O1["O1 Spike"] --> O2["O2 Cache de leitura"]
    O2 --> O3["O3 Ecrã inicial e<br/>Pasta na nuvem"]
    O2 --> O4["O4 Fila de envio"]
    O3 --> FX["Fecho<br/>docs + pacote 0.3.0"]
    O4 --> FX
    FX -.-> O5["O5 opcional<br/>/delta"]
```

- O **O1** não mexe no código da aplicação e pode começar já, em paralelo com a Fase 9.
- O **O2** só começa depois de a 0.2.0 sair, para o OneDrive entrar na 0.3.0 sem atrasar o editor.
- O **O3** e o **O4** podem correr em paralelo (branches e sessões separadas): o O3 mexe na abertura e na navegação, o O4 na gravação. Ambos tocam em `window.rs`, em funções diferentes (`open_file`/`on_folder_scanned` contra `rotate`/`setup_rename`/exportação); quem entrar depois na `main` resolve os conflitos.

Tamanhos relativos: P (≤ 1 dia), M (2–4 dias), G (≥ 1 semana).

### O1 — Spike e medições · `feat/onedrive-spike`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| 1.1 | Exemplo `cloud_probe` que, sobre um URI `onedrive://`, lista uma pasta com os atributos do plano, transfere um ficheiro com progresso, lê o `preview::icon`, faz `replace` com etag certo e errado e `set_display_name`, tudo numa pasta de teste `Optic-teste`, e imprime os tempos | `rust/examples/cloud_probe.rs` | M |
| 1.2 | Repetir as medições pela montagem FUSE (`/run/user/…/gvfs/`) para ter a referência do comportamento atual | — | P |
| 1.3 | Deixar o monitor de pasta ligado e alterar ficheiros pelo telemóvel/web: registar se e quando chegam eventos | `cloud_probe` (modo `monitor`) | P |
| 1.4 | Servidor de testes: `rclone serve webdav` (no Debian 13) + `dav://localhost`; confirmar que corre no contentor `debian:trixie` da CI com `dbus-run-session` e `gvfs-backends` | `build-aux/dav-test-server.sh` | M |
| 1.5 | Registar números em `docs/medicoes.md` e conclusões aqui; fechar as decisões em aberto que dependem do spike (margem, janela de 30 dias, custo de percorrer árvores fixadas) | `docs/medicoes.md`, `docs/onedrive.md` | P |

**Critério de continuar:** `replace` com etag e `display-name` funcionam como o plano assume. Se não, rever o plano antes do O2 (por exemplo, a opção B passa a obrigatória).

### O2 — Cache de leitura · `feat/onedrive-leitura`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| 2.1 | Dependência `rusqlite` com a `libsqlite3` do sistema; `libsqlite3-dev` em `Build-Depends` e na CI; crates no tarball | `rust/Cargo.toml`, `debian/control`, `.github/workflows/ci.yml`, `build-aux/dist-vendor.sh` | P |
| 2.2 | Tipos puros: `ItemKey` (conta, ID, etag), `SyncState`, `Source` (`Local(PathBuf)` / `Remote(gio::File)`), com testes | `rust/src/cloud/mod.rs`, `rust/src/lib.rs` | P |
| 2.3 | Índice SQLite com esquema versionado: itens, pastas, ficheiros em cache, pins (já com a tabela de envios para o O4); modo WAL; testes com base temporária | `rust/src/cloud/index.rs` | M |
| 2.4 | Política de espaço: `query_filesystem_info` + função pura que escolhe o que libertar (margem de 5% / 1 GB; fixados e pendentes intocáveis); testes | `rust/src/cloud/space.rs` | P |
| 2.5 | Thread de transferências: listar (`enumerate_children` → índice), transferir conteúdo para temporário + `rename` na cache, miniaturas, `query_info` do etag; filas por prioridade (atual > vizinhas > fixadas/recentes > novas) e cancelamento; `NetworkMonitor` e `PowerProfileMonitor` | `rust/src/cloud/fetch.rs` | G |
| 2.6 | Deteção: volumes OneDrive do `VolumeMonitor`; pastas sincronizadas (`sync_dir` do cliente `onedrive`, montagens `fuse.rclone` de remotos OneDrive); tradução de um item remoto para o caminho sincronizado quando existe | `rust/src/cloud/detect.rs` | M |
| 2.7 | Janela: `open_file` aceita `Source::Remote`; `load` pede à thread de transferências e entrega o caminho na cache ao `ImageLoader`; `on_folder_scanned` com a listagem remota ordenada por `display-name`; pré-carregar ±2 | `rust/src/window.rs` | G |
| 2.8 | Interface mínima da transferência: miniatura ampliada + barra de progresso + Cancelar; estado no subtítulo; `Adw.Banner` sem ligação | `data/ui/window.blp`, `rust/src/window.rs` | M |
| 2.9 | Cache do OCR: para ficheiros remotos, `cache_key` junta conta + ID + etag às `OcrOptions` (em vez de caminho + mtime) | `rust/src/ocr/service.rs` | P |
| 2.10 | Fixar: marca recursiva no índice, transferência ao abrir a pasta, fotos abertas recentemente e fotos novas (janela em dias); revalidação da árvore fixada ao abrir, ao atualizar e no arranque | `rust/src/cloud/fetch.rs`, `rust/src/cloud/index.rs` | M |
| 2.11 | Chaves GSettings (margem em percentagem e mínimo, janela das fotos novas, pré-carregar em ligação limitada) e grupo "Nuvem" na janela de Preferências | `data/io.github.mr0xff.Optic.gschema.xml`, `data/ui/preferences.blp`, `rust/src/preferences.rs` | P |
| 2.12 | Registar no `gtk::RecentManager` todas as imagens abertas | `rust/src/window.rs` | P |
| 2.13 | Testes de integração com o WebDAV da 1.4 (listar, transferir, etag mudado, sem rede); ignorados quando o servidor não está disponível | `rust/tests/cloud.rs` | M |
| 2.14 | Harness: abrir um URI remoto e medir primeiro frame, imagem seguinte e frames durante a transferência; números em `docs/medicoes.md` | `rust/examples/harness.rs`, `docs/medicoes.md` | P |

### O3 — Ecrã inicial e página "Pasta na nuvem" · `feat/onedrive-navegacao`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| 3.1 | Ecrã inicial no lugar da página `empty`: cabeçalho atual + grupos "Na nuvem", "Pastas fixadas", "Recentes na nuvem" e rodapé de espaço; construído só quando não há ficheiro e preenchido depois do primeiro frame | `data/ui/home.blp`, `rust/src/home.rs`, `data/ui/window.blp`, `data/meson.build`, `data/optic.gresource.xml` | M |
| 3.2 | Estados de cada conta: ligada, a ligar (`gio::Volume::mount`), sessão expirada (abrir Definições → Contas online), sem rede, nenhuma conta | `rust/src/home.rs` | M |
| 3.3 | Página "Pasta na nuvem": `Adw.NavigationView`, `gtk::GridView` com modelo de pastas + fotos, célula com miniatura pedida no `bind` e cancelada no `unbind`, emblemas, células-esqueleto, esbatido sem rede | `data/ui/cloud-folder.blp`, `rust/src/cloud_folder.rs` | G |
| 3.4 | Barra da página: título com popover do caminho, alternar "Fixar", Atualizar, menu de ordenação; diferenças da revalidação aplicadas ao modelo sem perder a posição | `rust/src/cloud_folder.rs` | M |
| 3.5 | Abrir uma foto da grelha com a lista da pasta já pronta; botão voltar no visualizador que regressa à grelha na mesma posição | `rust/src/window.rs`, `data/ui/window.blp` | M |
| 3.6 | Menus de contexto (conta, pasta fixada, miniatura recente) e diálogo "Gerir espaço" (`Adw.PreferencesDialog`; as opções ficam nas Preferências, o diálogo mostra o espaço por pasta e liberta) | `rust/src/home.rs`, `data/ui/home.blp` | M |
| 3.7 | Acessibilidade: nomes acessíveis das células ("praia.jpg, neste dispositivo"), navegação por teclado na grelha e no ecrã inicial | `rust/src/cloud_folder.rs`, `rust/src/home.rs` | P |
| 3.8 | Harness: capturas do ecrã inicial e da página com um índice preparado (1 000 fotos falsas); `anim` a deslizar; metas de abertura de pasta e miniaturas | `rust/examples/harness.rs`, `docs/medicoes.md` | M |

### O4 — Fila de envio · `feat/onedrive-escrita`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| 4.1 | Fila de envio: diário na tabela de envios, thread com novas tentativas e espera crescente, retoma quando há rede e no arranque | `rust/src/cloud/upload.rs`, `rust/src/cloud/index.rs` | G |
| 4.2 | Guardar cópia e substituir original para ficheiros remotos: o `export::save` grava na cache (nome da cópia a partir do `display-name`), depois entra na fila (`replace` com etag de base) | `rust/src/export.rs`, `rust/src/window.rs` | M |
| 4.3 | `Ctrl+R` remoto: mesmo caminho do 4.2 | `rust/src/window.rs` (`rotate`) | P |
| 4.4 | `F2` remoto: validação de `rename.rs`, `set_display_name` pela fila | `rust/src/rename.rs`, `rust/src/window.rs` (`setup_rename`) | P |
| 4.5 | Conflitos: `WRONG_ETAG` grava `nome (conflito AAAA-MM-DD).ext` ao lado; notificação com ação "Ver detalhes" | `rust/src/cloud/upload.rs` | M |
| 4.6 | Processo vivo até a fila esvaziar (`hold`/`release`) e `GNotification` de progresso e erros | `rust/src/main.rs`, `rust/src/cloud/upload.rs` | P |
| 4.7 | Estado de envio na interface: emblemas, subtítulo, toasts, "Ver envios pendentes" | `rust/src/window.rs`, `rust/src/cloud_folder.rs`, `rust/src/home.rs` | M |
| 4.8 | Testes: retoma do diário após matar o processo, conflito com etag mudado no WebDAV, nomes de cópia e de conflito | `rust/tests/cloud.rs`, testes unitários em `upload.rs` | M |

### Fecho — documentação e pacote 0.3.0 · `feat/onedrive-v0.3`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| F.1 | README, página de manual (ecrã inicial, fixar, estados, sem ligação) e atalhos novos (`Alt+←`) | `README.md`, `data/optic.1`, `data/ui/shortcuts.blp` | P |
| F.2 | Metainfo com a release 0.3.0 e captura da página "Pasta na nuvem" | `data/io.github.mr0xff.Optic.metainfo.xml.in` | P |
| F.3 | Pacote: `libsqlite3-0` e `gvfs-backends` (Recommends) nas dependências; `build-aux/make-deb.sh` sem erros nem avisos do `lintian` | `debian/control`, `debian/changelog` | P |
| F.4 | Plano do Flatpak: permissões `org.gtk.vfs.*`, `xdg-run/gvfs` e portal Background | `docs/empacotamento-flatpak-kde.md` | P |
| F.5 | Roadmap do `CLAUDE.md` com a v0.3 (OneDrive) a apontar para este documento | `CLAUDE.md` | P |

### O5 — Opcional · `feat/onedrive-delta`

Só se as medições do O1/O2 mostrarem que revalidar as listagens é lento. Detalhar nessa altura: token OAuth do GOA, `libsoup3`, `/delta` por pasta fixada e tradução dos IDs para os URIs do GVfs.

## Testes

O código remoto trabalha com qualquer `gio::File`, por isso não depende do OneDrive para ser testado:

- `cloud/mod.rs` e `cloud/index.rs`: testes unitários sem GTK nem rede (estados, chaves, libertação da cache, diário).
- Integração com um servidor WebDAV local (`rclone serve webdav`, acedido por `dav://localhost` através do `gvfs-backends`): listagem, transferência, `replace` com etag, conflito e retoma do diário.
- Harness: ecrã inicial e página "Pasta na nuvem" com um índice preparado, capturas e medições de frames.
- OneDrive real: lista de verificação manual por fase.

## Riscos

| Risco | Impacto | Mitigação |
| --- | --- | --- |
| Backend `gvfsd-onedrive` imaturo (introduzido no GVfs 1.54) | Erros ou lentidão fora do nosso controlo | Spike O1 antes de escrever código; falhar com mensagens claras; testes com WebDAV para separar os nossos erros dos do backend |
| Nomes internos são IDs | Ordenação e nomes de cópias errados | Usar sempre `display-name`; confirmar no O1 |
| Sessão do GOA expira | Envios falham | Estado "Inicie sessão novamente"; a fila espera, não descarta |
| Edição simultânea noutro dispositivo | Perda de dados | `replace` com etag; conflito grava ao lado |
| Cache sem limite fixo enche o disco | Disco cheio, sistema instável | Margem de espaço livre verificada antes de cada transferência; libertação automática; fixar só transfere o que se abre; "Gerir espaço" |
| Processo morto com envios pendentes | Alteração só local | Diário SQLite; retoma no arranque; ficheiros pendentes nunca saem da cache |
| Ecrã inicial atrasa o arranque | Meta de 150 ms | Não construído quando há ficheiro; preenchido depois do primeiro frame |
| Página "Pasta na nuvem" crescer para galeria | Contra o "sem gestão de biblioteca" | Âmbito fechado: navegar, abrir e fixar |

## Decisões em aberto

- [x] Integração pelas Contas online + GVfs, sem login próprio nem registo de app na Microsoft
- [x] Ecrã inicial com a secção "Na nuvem", sem barra lateral
- [x] Ao clicar numa conta ou pasta: página própria "Pasta na nuvem" (não o `gtk::FileDialog`)
- [x] Mudanças remotas: opção A, revalidar pelo GVfs; a `/delta` da Graph fica para a fase opcional O5
- [x] Limite da cache: o espaço em disco, com uma margem de espaço livre (por omissão 5%, no mínimo 1 GB)
- [x] Fixar uma pasta inclui as subpastas, mas só transfere o que se abre e o que é recente (fotos abertas recentemente e fotos novas)
- [ ] Janela das fotos novas (30 dias?) e custo de percorrer árvores fixadas grandes, a medir no O1
- [x] Primeira versão só com o OneDrive; Google Drive, Nextcloud e outras contas ficam para depois
- [ ] Valor da margem de espaço livre (5% / 1 GB) confirmado com as medições do O2
