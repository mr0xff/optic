# Plano — OneDrive e ficheiros na nuvem

20 de dezembro de 2026 · Estado: **plano**; o spike O1 está feito e levou ao modelo híbrido (GVfs para ler, Microsoft Graph para o que o GVfs não garante). Nada está implementado na aplicação.

O Optic só abre ficheiros locais: `OpticWindow::open_file` recusa qualquer `gio::File` sem caminho ("Só são suportados ficheiros locais"), e o carregador, a navegação na pasta, o EXIF, o OCR, a exportação e o renomear trabalham com `Path` e `std::fs`. Este documento planeia o suporte ao OneDrive com três objetivos. A primeira versão é **só para o OneDrive**; outras contas do GNOME ficam de fora nesta ronda.

1. **Rapidez.** Abrir fotos do OneDrive pelo GNOME hoje é lento. O Optic passa a ter uma cache local que torna a segunda visita a uma pasta ou foto tão rápida como um ficheiro local.
2. **Alterações sincronizadas.** Tudo o que o Optic grava (guardar cópia, substituir, `Ctrl+R`, renomear) chega ao OneDrive, mesmo sem rede no momento ou com a janela fechada, e nunca sobrescreve uma alteração feita noutro lado.
3. **Aproveitar o que o GNOME já tem.** Sem login próprio nem registo de app na Microsoft: a conta e o token vêm das Contas online do GNOME, os ficheiros do GVfs, e a Microsoft Graph só entra onde o GVfs não chega (ver [modelo híbrido](#modelo-híbrido)).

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
| Alterações remotas sobrescritas | 0 | Teste de conflito com cTag alterado |

## Princípios

1. **O GVfs lê, a Graph garante, o Optic memoriza.** Listar, transferir e renomear passam pelo GVfs (`onedrive://`); enviar com verificação do cTag, detetar mudanças remotas, confirmar o cTag atual e obter miniaturas grandes passam pela Microsoft Graph com o token das Contas online. A memória entre sessões — metadados, miniaturas, conteúdo, fila de envio — é do Optic.
2. **A cadeia atual continua a receber caminhos locais.** Uma foto remota é transferida para a cache e o carregador, o EXIF, o OCR (`tesseract` precisa de um ficheiro) e o exportador recebem esse caminho. As regras de ouro 1, 3 e 4 ficam intactas.
3. **Uma pasta sincronizada local ganha sempre.** Se a foto existir numa pasta mantida por um cliente de sincronização (`~/OneDrive` do cliente `onedrive` do Debian, montagem `rclone` de um remoto OneDrive), o Optic abre essa cópia e não usa a própria cache.
4. **Nunca sobrescrever às cegas.** Todo o envio vai pela Graph com `If-Match: <cTag de base>` — o cTag, a marca do conteúdo, e não o eTag, que o OneDrive muda sozinho durante 10–20 s depois de cada envio (tarefa 1.6); se o ficheiro mudou no servidor (412), o Optic grava ao lado (`nome (conflito AAAA-MM-DD).ext`) e avisa. Um ficheiro novo vai com `conflictBehavior=fail`, para nunca substituir um que já exista.
5. **Nada de rede no caminho do primeiro frame.** A interface mostra o que está em cache e atualiza quando a rede responde.
6. **O índice do Optic é a verdade logo a seguir a uma escrita.** O `gvfsd` guarda listagens durante 60 s e não sabe dos envios feitos pela Graph; até expirar, o Optic confia no próprio índice e não na listagem do GVfs.

## O que o GNOME já dá

Verificado no Debian 13: `gvfs-backends` 1.57.2 (inclui `gvfsd-onedrive`), `gnome-online-accounts` 3.54.5, `libmsgraph` 0.3.3.

| Peça | Uso no Optic |
| --- | --- |
| Contas online (GOA) | Conta (`ProviderType` `ms_graph`, serviço Ficheiros ativo) e estado (`AttentionNeeded`: sessão expirada); token OAuth para a Graph por D-Bus (`Account.EnsureCredentials` + `OAuth2Based.GetAccessToken`) |
| GVfs `onedrive://` | `enumerate_children` (nomes visíveis, etag, datas, tamanho), transferência com `gio::File::copy` (progresso e `Cancellable`), `set_display_name`; montagem do volume. **Não usado** (ver resultados do O1): `replace` (ignora o etag), monitor de pasta (só eventos locais), `preview::icon` (96 px) |
| `gio::VolumeMonitor` | Deteta as contas OneDrive e reage quando são ligadas ou desligadas (os volumes de outras contas são ignorados na primeira versão) |
| `gio::NetworkMonitor` | Ligação disponível e ligação limitada (`network-metered`) |
| `gio::PowerProfileMonitor` | Menos pré-carregamento no modo de poupança de energia |
| `gtk::RecentManager` | Recentes partilhados com o Ficheiros; fonte de "Recentes na nuvem" |
| Cache de miniaturas freedesktop (`~/.cache/thumbnails/large`) | Partilhada com o Ficheiros (Nautilus), nos dois sentidos |
| `GNotification` | Envios em curso, conflitos e erros, também com a janela fechada |
| `gio::File::query_filesystem_info` (`filesystem::free`, `filesystem::size`) | Espaço livre do disco da cache, que é o limite da cache |
| `GSettings` + janela de Preferências (`Ctrl+,`) | Grupo "Nuvem": margem de espaço livre, janela das fotos novas, pré-carregar em ligação limitada |

O que o GNOME **não** dá, e que o O1 confirmou: envio condicional, deteção de mudanças remotas, metadados frescos (o `gvfsd` guarda-os 60 s) e miniaturas maiores do que 96 px. A `libmsgraph` 0.3 também não tem a API `delta` do Drive. Por isso o Optic fala com a Graph nesses quatro pontos.

### Modelo híbrido

| Operação | Por onde | Porquê |
| --- | --- | --- |
| Listar uma pasta | GVfs (`enumerate_children`) | Nomes visíveis, tamanho e data; 60 s de cache no `gvfsd` não fazem mal à navegação. O `etag::value` do GVfs é o eTag da Graph, que muda sem o conteúdo mudar: mudanças detetam-se por tamanho + data, e só então se confirma o cTag |
| Transferir o conteúdo | GVfs (`gio::File::copy`) | Progresso e cancelamento prontos; a cache do Optic evita repetir |
| Renomear (`F2`) | GVfs (`set_display_name`) | Funciona; o URI devolvido traz o nome antigo, por isso o Optic constrói o novo |
| cTag atual de uma foto aberta | Graph (`GET /me/drive/items/{id}`) | O `query_info` do GVfs pode ter 60 s |
| Miniaturas da grelha | Graph (`GET /me/drive/items/{id}/thumbnails`, tamanho `medium`/`large`; pedidos agrupados com `$batch`) | O `preview::icon` só tem 96×72 px |
| Mudanças remotas e fotos novas | Graph (`GET /me/drive/items/{id}/delta`, com o `deltaLink` guardado no índice por pasta fixada) | O GVfs não avisa; percorrer a árvore custa ~0,5 s por pasta |
| Substituir original, `Ctrl+R` | Graph (`PUT …/content` com `If-Match: <cTag>`; > 4 MB por sessão de envio com `If-Match`) | O `replace` do GVfs ignora o etag; o cTag devolvido pelo envio serve de base ao envio seguinte, sem `GET` pelo meio |
| Guardar cópia | Graph (`PUT /me/drive/items/{pai}:/{nome}:/content` com `conflictBehavior=fail`) | Nunca substitui um ficheiro com o mesmo nome |

Tradução entre os dois mundos: o caminho de um URI `onedrive://<conta>/OneDrive/a/b.jpg` corresponde a `GET /me/drive/root:/a/b.jpg` na Graph; o ID que a Graph devolve fica no índice e passa a ser a chave do item. `Shared with me/` é só de leitura na primeira versão. Na conta pessoal (a testada) a `/delta` funciona em qualquer pasta; em contas profissionais só na raiz, o que obriga a filtrar o resultado por pasta fixada.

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
        U["Fila de envio (cloud/upload.rs)<br/>PUT com If-Match, novas tentativas"]
        G["Cliente Graph (cloud/graph.rs)<br/>token do GOA, libsoup3"]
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
    F -- "cTag, miniaturas, delta" --> G
    U -- envios --> G
```

Módulos novos, sem GTK onde possível (regra 7): `cloud/mod.rs` (tipos e o `enum` de estados, puros e testáveis), `cloud/index.rs`, `cloud/detect.rs`, `cloud/fetch.rs`, `cloud/upload.rs`, `cloud/goa.rs` (token por D-Bus, sem crates novas) e `cloud/graph.rs` (pedidos à Graph, puros na construção e na interpretação das respostas, testáveis sem rede); interface em `home.rs` + `data/ui/home.blp` e `cloud_folder.rs` + `data/ui/cloud-folder.blp`. Dependência nova: `rusqlite` ligada à `libsqlite3` do sistema (`libsqlite3-dev` no build, `libsqlite3-0` no pacote), pelas escritas atómicas do diário de envios; e `soup3` **0.8** (a 0.9 exige Rust 1.92; a 0.8 usa o `glib`/`gio` 0.21 do Optic e Rust ≥ 1.70) com a `libsoup-3.0` do Debian (3.6; `libsoup-3.0-dev` no build, `libsoup-3.0-0` no pacote). As respostas JSON usam o `serde_json` que o Optic já tem.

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

Tudo em `~/.cache/optic/cloud/`, indexado em SQLite. Chave de cada item: conta + ID do item + cTag (o eTag muda sem o conteúdo mudar e obrigaria a transferir de novo).

1. **Metadados.** Por pasta: ID da Graph, caminho, nome visível, cTag, tamanho, datas, tipo; por pasta fixada, o `deltaLink`. Uma pasta já visitada é mostrada a partir do índice e revalidada em segundo plano (`enumerate_children` do GVfs; nas pastas fixadas, a `/delta`); a diferença é aplicada ao modelo sem perder a posição de deslocamento.
2. **Miniaturas.** Pedidas à Graph no tamanho da célula (`medium`, ~176 px; `large`, até 800 px, para a miniatura ampliada no visualizador), agrupadas em `$batch` de até 20, e gravadas também na cache freedesktop. Só se pedem as das células visíveis da grelha (pedido no `bind`, cancelado no `unbind`).
3. **Conteúdo.** O ficheiro completo. **Sem limite fixo: o limite é o espaço em disco.** A cache cresce enquanto o disco onde está (`~/.cache`) tiver espaço livre acima de uma margem (por omissão 5% do disco, no mínimo 1 GB; GSettings). Abaixo da margem, liberta primeiro o menos usado; ficheiros fixados e ficheiros com envios pendentes nunca saem. Se mesmo assim não houver espaço, deixa de transferir para a cache e mostra a foto só a partir da memória, com um aviso.

**Abrir uma foto remota:** metadados do índice → miniatura (ampliada no canvas, sem OCR) → imagem completa da cache ou da rede, com progresso e cancelável → em segundo plano, um `GET` da Graph confirma o cTag (o `query_info` do GVfs pode ter 60 s) e, se mudou, a foto é recarregada.

**Pré-carregamento:** ±2 imagens vizinhas (em vez de 1), duas transferências em paralelo, pausado em ligação limitada e no modo de poupança.

**Fixar uma pasta** ("Manter sempre neste dispositivo") vale para a pasta **e as subpastas**, mas não transfere tudo de uma vez: só fica em cache o que está a ser acedido e o que é recente.

- Fixar marca a árvore no índice; nada é transferido nesse momento.
- Ao abrir uma pasta fixada (ou uma subpasta dela), as fotos dessa pasta são transferidas em segundo plano e passam a "Sempre neste dispositivo". Subpastas nunca abertas ficam só com metadados e miniaturas.
- "Recente" quer dizer duas coisas, e ambas ficam em cache mesmo em subpastas nunca abertas:
  - **Abertas recentemente:** as fotos de "Recentes na nuvem" ficam fixadas enquanto estiverem nos recentes.
  - **Novas:** fotos da árvore fixada criadas ou alteradas nos últimos 30 dias (janela em GSettings, 30 por omissão). São descobertas pela `/delta` da pasta fixada: o primeiro pedido percorre a árvore uma vez e guarda o `deltaLink`; os seguintes só devolvem o que mudou. Corre ao abrir uma pasta da árvore, ao premir "Atualizar", no arranque e de 5 em 5 minutos enquanto o Optic está aberto, com prioridade baixa e pausado em ligação limitada.
- O progresso aparece no subtítulo da pasta ("A transferir 34 de 248"); em ligação limitada a transferência espera, salvo se o utilizador a iniciar à mão.
- Desafixar devolve os ficheiros ao estado "Neste dispositivo", e a libertação normal decide quando saem.

**OCR:** a chave da cache atual (`~/.cache/optic/ocr`, por caminho + mtime) passa a usar conta + ID + cTag para ficheiros remotos; uma foto que não mudou nunca é reconhecida duas vezes.

## Sincronização

### Do Optic para o OneDrive — fila de envio

1. Cada gravação (guardar cópia, substituir original, `Ctrl+R`, `F2`) é aplicada primeiro à cópia em cache; o utilizador vê o resultado logo.
2. A operação entra no diário SQLite: tipo, conta, ID do item, cTag de base, ficheiro local, tentativas.
3. A thread de envio usa a Graph: `PUT …/content` com `If-Match: <cTag de base>` (sessão de envio acima de 4 MB; envios seguidos do mesmo ficheiro encadeiam o cTag devolvido), ficheiros novos com `conflictBehavior=fail`; renomear usa o `set_display_name` do GVfs. Novas tentativas com espera crescente (respeitando o `Retry-After` dos 429/503), novo token do GOA num 401, e retoma quando o `NetworkMonitor` volta a dar ligação.
4. cTag diferente no servidor (412 *Precondition Failed*) ou nome já ocupado (409): grava `nome (conflito AAAA-MM-DD).ext` ao lado e avisa por notificação; nunca sobrescreve.
5. Fechar a janela com envios pendentes: o processo fica vivo (`gio::Application::hold`) até a fila esvaziar, com uma notificação; se for morto, retoma no arranque seguinte. No Flatpak, pedir o portal Background.

### Do OneDrive para o Optic — mudanças feitas noutro lado

Pela Graph, porque o GVfs não avisa (O1): a `/delta` de cada pasta fixada, pedida de 5 em 5 minutos com o Optic aberto, descobre fotos novas, alteradas e apagadas; ao abrir uma foto, um `GET` do item confirma o cTag. Pastas não fixadas são revalidadas pela listagem do GVfs ao abrir e ao premir "Atualizar" (com a cache de 60 s do `gvfsd`, suficiente para navegar).

## Interface

### Ecrã inicial

A página `empty` de `window.blp` (hoje um `Adw.StatusPage`) passa a `home`: `ScrolledWindow` → `Adw.Clamp` → caixa vertical com o cabeçalho atual ("Nenhuma imagem aberta", botão "Abrir…") e três `Adw.PreferencesGroup`:

| Grupo | Conteúdo | Fonte |
| --- | --- | --- |
| Na nuvem (sufixo: botão Atualizar) | Uma `Adw.ActionRow` por conta ou pasta sincronizada, com o estado no subtítulo | `cloud/detect.rs` |
| Pastas fixadas | Nome, número de fotos, espaço, estado de envio | Índice SQLite |
| Recentes na nuvem ("Ver tudo") | Uma fila de miniaturas com emblema de estado | `gtk::RecentManager` filtrado por URIs remotos + índice |

Rodapé: "1,4 GB usados neste dispositivo · 38 GB livres · Gerir espaço", que abre um `Adw.PreferencesDialog` (espaço por pasta, margem de espaço livre, "Libertar o que não está fixado").

Estados de uma conta: ligada; a ligar (`Adw.Spinner`, `gio::Volume::mount`); desligada ou sessão expirada (`AttentionNeeded` do GOA ou 401 depois de pedir um token novo: "Inicie sessão novamente" → Definições → Contas online); sem rede ("Sem ligação · 3 pastas disponíveis", com `Adw.Banner` no topo). Sem nenhuma conta, o grupo dá lugar a uma linha "Ligar uma conta na nuvem".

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

- [x] Medir no i5-6500: listagens, transferência de uma foto de 12 MP, latência e tamanho do `preview::icon`, pela API GIO e pela montagem FUSE (números em [medicoes.md](medicoes.md#onedrive-pelo-gvfs-spike-o1-do-plano-do-onedrive))
- [x] Confirmar nomes, `replace` com etag e monitor de pasta (resultados abaixo: dois dos três pressupostos falham)
- [x] Números e conclusões registados neste documento
- [x] Servidor de testes em Docker: WebDAV (`rclone serve webdav`) para o lado GVfs e uma Graph simulada para o lado Graph, tarefa 1.4 ([tests/cloud](../tests/cloud/README.md))
- [x] Confirmar o lado Graph com a conta real (token do GOA, `GET` por caminho, `PUT` com `If-Match` errado → 412, miniaturas, `/delta`), tarefa 1.6

#### Resultados do O1 (20 de dezembro de 2026)

Medido com `rust/examples/cloud_probe.rs` contra uma conta real (escritas só numa pasta de teste, apagada no fim) e confirmado no código do `gvfsd-onedrive` 1.57.2 (`daemon/gvfsbackendonedrive.c`).

| Pressuposto do plano | Resultado |
| --- | --- |
| `standard::name` é o ID e `display-name` o nome visível | **Não é preciso:** os dois são o nome visível; os URIs `onedrive://` usam caminhos legíveis. A raiz do volume tem `OneDrive/` (a unidade) e `Shared with me/` |
| `replace` com etag errado devolve `WRONG_ETAG` | **Falha.** O backend ignora o etag (só o escreve no registo de depuração) e sobrescreve sempre. O backend local recusa como esperado |
| O monitor de pasta avisa de mudanças feitas noutro dispositivo | **Falha.** O monitor (`GDaemonFileMonitor`) só emite eventos das operações feitas pelo próprio GVfs; o backend nunca consulta o servidor |
| `query_info` confirma o etag atual | **Não fiável:** metadados e listagens ficam em cache no `gvfsd` durante 60 s (`REBUILD_ENTRIES_TIMEOUT`), e um caminho apagado continua a resolver até a montagem ser refeita |
| `preview::icon` serve as miniaturas da grelha | **Insuficiente:** 96×72 px, seja qual for o tamanho pedido |

Outros defeitos encontrados, a contornar se o GVfs for usado:

- `set_display_name` devolve o URI com o nome antigo (o ficheiro fica bem renomeado).
- Depois de renomear, o backend guarda uma entrada antiga e recusa apagar a pasta ("Directory not empty") até a montagem ser refeita.
- `LoadableIcon::load` do gio-rs dá *segmentation fault* com o `GVfsIcon`, que devolve o tipo a NULL; e o stream da miniatura não devolve fim de ficheiro. O `cloud_probe` chama `g_loadable_icon_load` pela FFI e pára na leitura curta.
- O GVfs não guarda conteúdo: cada abertura transfere o ficheiro inteiro outra vez (1,7–3 s para 1,66 MB), o que confirma a necessidade da cache do Optic.

**Critério de continuar: não cumprido pelo GVfs sozinho.** Sem `replace` condicional nem deteção de mudanças remotas, o GVfs não garante a regra "nunca sobrescrever às cegas" nem descobre fotos novas sem percorrer a árvore (~0,5 s por pasta). **Decisão:** modelo híbrido — o GVfs continua a ler, listar e renomear; a Graph, com o token do GOA, faz os envios condicionais, a `/delta`, o etag fresco e as miniaturas. O O1 só fecha quando a tarefa 1.6 confirmar o lado Graph.

#### Resultados da tarefa 1.6 — lado Graph (20 de dezembro de 2026)

Medido com `cloud_probe graph …` contra a mesma conta (pessoal, `driveType` `personal`), com escritas só numa pasta de teste, apagada no fim (`DELETE` → 204). O spike usa o `curl` para os pedidos, com o token passado pela entrada padrão; a `soup3` só entra no O2, quando a `libsoup-3.0-dev` estiver instalada.

| Pressuposto | Resultado |
| --- | --- |
| O token do GOA serve para a Graph | **Sim.** `EnsureCredentials` + `GetAccessToken` por D-Bus em 8–11 ms; `GET /me/drive` → 200 |
| Ficheiro novo com `conflictBehavior=fail` nunca substitui | **Sim:** 201 da primeira vez, 409 `nameAlreadyExists` da segunda |
| `PUT` com `If-Match` errado devolve 412 | **Sim:** 412 `notAllowed` |
| `PUT` com o **eTag** atual passa | **Não de forma fiável.** Depois de cada envio o OneDrive muda o eTag sozinho durante 10–20 s (`,4` → `,5` → `,7` sem ninguém mexer), enquanto o cTag e a data se mantêm; um `If-Match` com o eTag lido pouco antes deu 412. Rodar duas vezes seguidas daria um falso conflito |
| `PUT` com o **cTag** atual passa | **Sim**, mesmo logo a seguir a outro envio; com um cTag antigo, 412. **Decisão:** a base dos envios e a chave da cache passam a ser o cTag |
| Miniaturas maiores do que 96 px | **Sim:** `small` 96, `medium` 176 e `large` 800 px (metadados quadrados para uma foto 4:3); `$batch` com 2 pedidos de miniaturas em 1,5 s, todos 200 |
| `/delta` dá um `deltaLink` utilizável | **Sim:** primeira volta com 3 itens em 2,2 s; sem mudanças, 0 itens em 1,4 s; depois de um envio, só a pasta e o ficheiro novo, em 1,8 s |
| O GVfs e a Graph veem o mesmo | **Não de imediato:** com a pasta em cache no `gvfsd`, um ficheiro enviado pela Graph só apareceu na listagem do GVfs ao fim de ~60 s (confirma o princípio 6) |

Cada pedido custou 1,4–3,5 s no total, dos quais ~0,6–0,9 s a abrir a ligação TLS (um `curl` por pedido). O cliente do O2 tem de reutilizar a ligação (`soup3::Session`), agrupar miniaturas em `$batch` e nunca pôr a Graph no caminho do primeiro frame. Números em [medicoes.md](medicoes.md#lado-graph-tarefa-16).

**Critério de continuar: cumprido.**

#### Resultados da tarefa 1.4 — servidores de teste (20 de dezembro de 2026)

`tests/cloud/compose.yaml` arranca o `rclone serve webdav` (`rclone/rclone:1.76.1`, em `dav://localhost:8180/`) e a Graph simulada (`tests/cloud/graph-mock/graph_mock.py`, só biblioteca padrão de Python, em `http://localhost:8181/v1.0`) sobre o **mesmo volume**: o que entra por um lado aparece no outro, como uma alteração feita noutro dispositivo. O `cloud_probe` fala com a simulada com `OPTIC_GRAPH_URL` e `OPTIC_GRAPH_TOKEN` (o token falso é recusado sem o URL, para nunca chegar à Graph real).

A sequência da 1.6 corrida contra os contentores dá os mesmos códigos que a conta real: 201/409 com `conflictBehavior=fail`, 412 com `If-Match` errado ou cTag antigo, 200 com o cTag atual, miniaturas 96/176/800 px, `$batch` e `/delta` (primeira volta, sem mudanças → 0 itens, incremental). O cruzamento também bate:

| Ação pelo GVfs (WebDAV) | Visto pela Graph simulada |
| --- | --- |
| Substituir o conteúdo | Mesmo ID, cTag novo |
| Renomear | Mesmo ID e cTag, eTag novo; na `/delta` vem com o nome novo |
| Apagar | `/delta` traz o item com `deleted` |
| Transferir um ficheiro enviado pela Graph | Conteúdo igual, byte a byte |

Depois de reiniciar o simulador, o `deltaLink` antigo dá 410 `resyncRequired`, o caso em que o Optic tem de recomeçar a `/delta` do zero. O simulador tem 12 testes próprios (`test_graph_mock.py`) que correm no `meson test` sem Docker, incluindo o eTag que muda sozinho (um `If-Match` com o eTag devolvido por um envio falha uns segundos depois; com o cTag passa), sessões de envio por partes e falhas 429 injetadas com `Retry-After`.

**Na CI:** os serviços do GitHub Actions não aceitam argumentos de arranque (o `rclone` precisa de `serve webdav …`) nem imagens por construir, por isso a CI corre só os testes do simulador, pelo `meson test`. Os testes de integração da 2.13 arrancam lá a Graph simulada como processo (`python3 graph_mock.py`) e o WebDAV com o pacote `rclone` do Debian, com o `gvfsd` numa sessão D-Bus própria (`dbus-run-session`).

O O1 fica fechado.

### Fase O2 — Cache de leitura · `feat/onedrive-leitura`

- [ ] `open_file` aceita `gio::File` remotos; a cadeia atual recebe o caminho na cache
- [ ] Índice SQLite, três níveis de cache, libertação pela margem de espaço livre, pré-carregamento sensível à rede e à energia
- [ ] Cliente Graph com o token do GOA: item por caminho, cTag fresco, miniaturas em `$batch`, `/delta` com `deltaLink` guardado
- [ ] Fixar pastas com subpastas, transferindo só ao abrir, as fotos abertas recentemente e as fotos novas da árvore fixada (pela `/delta`)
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
- [ ] Envios pela Graph com `If-Match`; conflito (412/409) grava ao lado e notifica; nunca sobrescreve
- [ ] Processo vivo até a fila esvaziar, com notificação

Depois do O3 e do O4 vem o fecho da 0.3.0: README, página de manual, `shortcuts.blp`, metainfo, pacote e permissões do Flatpak (`--talk-name=org.gtk.vfs.*`, `--talk-name=org.gnome.OnlineAccounts`, `--filesystem=xdg-run/gvfs`, portal Background; ver [empacotamento-flatpak-kde.md](empacotamento-flatpak-kde.md)). As tarefas estão no [plano de ação](#plano-de-ação).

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
```

- O **O1** não mexe no código da aplicação e pode correr em paralelo com a Fase 9; está concluído (tarefas 1.1–1.6).
- O **O2** só começa depois de a 0.2.0 sair, para o OneDrive entrar na 0.3.0 sem atrasar o editor.
- O **O3** e o **O4** podem correr em paralelo (branches e sessões separadas): o O3 mexe na abertura e na navegação, o O4 na gravação. Ambos tocam em `window.rs`, em funções diferentes (`open_file`/`on_folder_scanned` contra `rotate`/`setup_rename`/exportação); quem entrar depois na `main` resolve os conflitos.

Tamanhos relativos: P (≤ 1 dia), M (2–4 dias), G (≥ 1 semana).

### O1 — Spike e medições · `feat/onedrive-spike`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| 1.1 | Exemplo `cloud_probe` que, sobre um URI `onedrive://`, lista uma pasta com os atributos do plano, transfere um ficheiro com progresso, lê o `preview::icon`, faz `replace` com etag certo e errado e `set_display_name`, tudo numa pasta de teste `Optic-teste`, e imprime os tempos | `rust/examples/cloud_probe.rs` | M |
| 1.2 | Repetir as medições pela montagem FUSE (`/run/user/…/gvfs/`) para ter a referência do comportamento atual | — | P |
| 1.3 | Deixar o monitor de pasta ligado e alterar ficheiros pelo telemóvel/web: registar se e quando chegam eventos | `cloud_probe` (modo `monitor`) | P |
| 1.4 | Servidor de testes em Docker (`docker compose`): `rclone serve webdav` (imagem oficial `rclone/rclone`) acedido por `dav://localhost` para o lado GVfs, e uma Graph simulada (servidor HTTP pequeno que responde a item por caminho, `PUT` com `If-Match` → 412, `/delta` com `deltaLink`, miniaturas e `$batch`) para o lado Graph; o Optic aponta para ela com `OPTIC_GRAPH_URL` e um token falso, só em testes. Na CI correm os testes do simulador pelo `meson test`; os serviços do GitHub Actions não servem para o `rclone` (ver resultados) | `tests/cloud/compose.yaml`, `tests/cloud/graph-mock/`, `meson.build` | M |
| 1.5 | Registar números em `docs/medicoes.md` e conclusões aqui; fechar as decisões em aberto que dependem do spike (margem, janela de 30 dias, custo de percorrer árvores fixadas) | `docs/medicoes.md`, `docs/onedrive.md` | P |
| 1.6 | Lado Graph no `cloud_probe`: token pelo D-Bus do GOA (sem o imprimir), `GET /me/drive/root:/caminho`, `PUT` com `If-Match` (eTag e cTag) certo e errado numa pasta de teste, miniaturas e `$batch`, `/delta` de uma pasta (primeira volta e incremental); pedidos pelo `curl` com o token na entrada padrão | `rust/examples/cloud_probe.rs` | M |

**Critério de continuar** (revisto depois das medições): o token do GOA serve para a Graph, o `PUT` com `If-Match` errado devolve 412, a `/delta` devolve um `deltaLink` utilizável e as miniaturas chegam em tamanho útil. **Cumprido** na tarefa 1.6, com uma correção ao plano: `If-Match` com o cTag e não com o eTag. As miniaturas levaram 1,3–1,5 s cada com uma ligação nova; com a ligação reutilizada e `$batch` devem descer para perto do tempo do servidor (a confirmar no O2). A 1.4 também está feita (ver resultados).

### O2 — Cache de leitura · `feat/onedrive-leitura`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| 2.1 | Dependências `rusqlite` (com a `libsqlite3` do sistema) e `soup3` 0.8; `libsqlite3-dev` e `libsoup-3.0-dev` em `Build-Depends` e na CI; crates no tarball | `rust/Cargo.toml`, `debian/control`, `.github/workflows/ci.yml`, `build-aux/dist-vendor.sh` | P |
| 2.2 | Tipos puros: `ItemKey` (conta, ID, cTag), `SyncState`, `Source` (`Local(PathBuf)` / `Remote(gio::File)`), com testes | `rust/src/cloud/mod.rs`, `rust/src/lib.rs` | P |
| 2.3 | Índice SQLite com esquema versionado: itens, pastas, ficheiros em cache, pins (já com a tabela de envios para o O4); modo WAL; testes com base temporária | `rust/src/cloud/index.rs` | M |
| 2.4 | Política de espaço: `query_filesystem_info` + função pura que escolhe o que libertar (margem de 5% / 1 GB; fixados e pendentes intocáveis); testes | `rust/src/cloud/space.rs` | P |
| 2.4b | Token: `cloud/goa.rs` encontra a conta `ms_graph` com Ficheiros ativo, chama `EnsureCredentials` e `GetAccessToken` por `gio::DBusProxy`, guarda o token em memória até expirar e pede outro num 401; nunca o escreve em disco nem em registos | `rust/src/cloud/goa.rs` | P |
| 2.4c | Cliente Graph: item por caminho e por ID, miniaturas com `$batch`, `/delta` com paginação (`@odata.nextLink`) e `deltaLink`, tratamento de 401/404/412/429/503 e `Retry-After`; construção dos pedidos e leitura das respostas em funções puras, testadas com JSON gravado | `rust/src/cloud/graph.rs` | G |
| 2.5 | Thread de transferências: listar pelo GVfs (`enumerate_children` → índice), transferir conteúdo pelo GVfs para temporário + `rename` na cache, miniaturas e cTag fresco pela Graph, `/delta` das pastas fixadas; filas por prioridade (atual > vizinhas > fixadas/recentes > novas) e cancelamento; `NetworkMonitor` e `PowerProfileMonitor` | `rust/src/cloud/fetch.rs` | G |
| 2.6 | Deteção: volumes OneDrive do `VolumeMonitor`; pastas sincronizadas (`sync_dir` do cliente `onedrive`, montagens `fuse.rclone` de remotos OneDrive); tradução de um item remoto para o caminho sincronizado quando existe | `rust/src/cloud/detect.rs` | M |
| 2.7 | Janela: `open_file` aceita `Source::Remote`; `load` pede à thread de transferências e entrega o caminho na cache ao `ImageLoader`; `on_folder_scanned` com a listagem remota ordenada por `display-name`; pré-carregar ±2 | `rust/src/window.rs` | G |
| 2.8 | Interface mínima da transferência: miniatura ampliada + barra de progresso + Cancelar; estado no subtítulo; `Adw.Banner` sem ligação | `data/ui/window.blp`, `rust/src/window.rs` | M |
| 2.9 | Cache do OCR: para ficheiros remotos, `cache_key` junta conta + ID + cTag às `OcrOptions` (em vez de caminho + mtime) | `rust/src/ocr/service.rs` | P |
| 2.10 | Fixar: marca recursiva no índice, transferência ao abrir a pasta, fotos abertas recentemente e fotos novas (janela em dias); revalidação da árvore fixada ao abrir, ao atualizar e no arranque | `rust/src/cloud/fetch.rs`, `rust/src/cloud/index.rs` | M |
| 2.11 | Chaves GSettings (margem em percentagem e mínimo, 5% e 1 GB; janela das fotos novas, 30 dias; pré-carregar em ligação limitada) e grupo "Nuvem" na janela de Preferências | `data/io.github.mr0xff.Optic.gschema.xml`, `data/ui/preferences.blp`, `rust/src/preferences.rs` | P |
| 2.12 | Registar no `gtk::RecentManager` todas as imagens abertas | `rust/src/window.rs` | P |
| 2.13 | Testes de integração com os servidores da 1.4 (listar e transferir pelo WebDAV; cTag, miniaturas e `/delta` pela Graph simulada; sem rede); localmente com o `compose.yaml`, na CI com `python3 graph_mock.py` e o pacote `rclone` do Debian, com o `gvfsd` em `dbus-run-session`; ignorados quando nenhum está disponível | `rust/tests/cloud.rs`, `.github/workflows/ci.yml` | M |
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
| 4.1 | Fila de envio: diário na tabela de envios, thread que envia pela Graph (`PUT …/content` com `If-Match`; sessão de envio acima de 4 MB), novas tentativas com espera crescente e `Retry-After`, retoma quando há rede e no arranque | `rust/src/cloud/upload.rs`, `rust/src/cloud/index.rs`, `rust/src/cloud/graph.rs` | G |
| 4.2 | Guardar cópia e substituir original para ficheiros remotos: o `export::save` grava na cache (nome da cópia a partir do `display-name`), depois entra na fila (substituir: `If-Match` com o cTag de base; cópia: `conflictBehavior=fail`) | `rust/src/export.rs`, `rust/src/window.rs` | M |
| 4.3 | `Ctrl+R` remoto: mesmo caminho do 4.2 | `rust/src/window.rs` (`rotate`) | P |
| 4.4 | `F2` remoto: validação de `rename.rs`, `set_display_name` do GVfs pela fila (o URI novo é construído pelo Optic, porque o backend devolve o antigo) | `rust/src/rename.rs`, `rust/src/window.rs` (`setup_rename`) | P |
| 4.5 | Conflitos: 412 ou 409 da Graph grava `nome (conflito AAAA-MM-DD).ext` ao lado; notificação com ação "Ver detalhes" | `rust/src/cloud/upload.rs` | M |
| 4.6 | Processo vivo até a fila esvaziar (`hold`/`release`) e `GNotification` de progresso e erros | `rust/src/main.rs`, `rust/src/cloud/upload.rs` | P |
| 4.7 | Estado de envio na interface: emblemas, subtítulo, toasts, "Ver envios pendentes" | `rust/src/window.rs`, `rust/src/cloud_folder.rs`, `rust/src/home.rs` | M |
| 4.8 | Testes: retoma do diário após matar o processo, conflito (412/409) na Graph simulada, nomes de cópia e de conflito | `rust/tests/cloud.rs`, testes unitários em `upload.rs` | M |

### Fecho — documentação e pacote 0.3.0 · `feat/onedrive-v0.3`

| # | Tarefa | Ficheiros | Tam. |
| --- | --- | --- | --- |
| F.1 | README, página de manual (ecrã inicial, fixar, estados, sem ligação) e atalhos novos (`Alt+←`) | `README.md`, `data/optic.1`, `data/ui/shortcuts.blp` | P |
| F.2 | Metainfo com a release 0.3.0 e captura da página "Pasta na nuvem" | `data/io.github.mr0xff.Optic.metainfo.xml.in` | P |
| F.3 | Pacote: `libsqlite3-0`, `libsoup-3.0-0`, e `gvfs-backends` e `gnome-online-accounts` (Recommends) nas dependências; `build-aux/make-deb.sh` sem erros nem avisos do `lintian` | `debian/control`, `debian/changelog` | P |
| F.4 | Plano do Flatpak: permissões `org.gtk.vfs.*`, `org.gnome.OnlineAccounts`, `xdg-run/gvfs` e portal Background | `docs/empacotamento-flatpak-kde.md` | P |
| F.5 | Roadmap do `CLAUDE.md` com a v0.3 (OneDrive) a apontar para este documento | `CLAUDE.md` | P |

## Testes

O lado GVfs trabalha com qualquer `gio::File` e o lado Graph aceita outro endereço (`OPTIC_GRAPH_URL`, só em testes), por isso nada depende do OneDrive para ser testado:

- `cloud/mod.rs`, `cloud/index.rs` e `cloud/graph.rs`: testes unitários sem GTK nem rede (estados, chaves, libertação da cache, diário, pedidos e respostas da Graph a partir de JSON gravado).
- Integração com os contentores Docker da tarefa 1.4: WebDAV (`rclone serve webdav`, por `dav://localhost`) para listar e transferir; Graph simulada para cTag (e um eTag que muda sozinho, como o real), miniaturas, `/delta`, envios com `If-Match`, conflitos e retoma do diário.
- Harness: ecrã inicial e página "Pasta na nuvem" com um índice preparado, capturas e medições de frames.
- OneDrive real: lista de verificação manual por fase.

## Riscos

| Risco | Impacto | Mitigação |
| --- | --- | --- |
| Backend `gvfsd-onedrive` imaturo (introduzido no GVfs 1.54) | Erros e defeitos fora do nosso controlo (O1 encontrou quatro) | Usado só para ler, listar e renomear; contornos documentados nos resultados do O1; testes com WebDAV para separar os nossos erros dos do backend |
| GVfs e Graph veem estados diferentes | Listagem do GVfs sem um envio feito pela Graph (até 60 s) | O índice do Optic é a verdade logo a seguir às suas escritas (princípio 6) |
| Token do GOA sem as permissões esperadas, ou mudança na Graph | Envios ou `/delta` falham | Tarefa 1.6 confirma antes do O2; erros claros e a fila espera; a Graph v1.0 é estável e versionada |
| eTag muda sozinho depois de cada envio | Falsos conflitos e transferências repetidas | cTag como base dos envios e chave da cache; mudanças pela listagem do GVfs detetadas por tamanho + data (tarefa 1.6) |
| Latência de cada pedido à Graph (1,4–3,5 s com ligação nova) | Miniaturas e confirmações lentas | Ligação reutilizada, `$batch`, índice local primeiro; a Graph nunca no caminho do primeiro frame |
| Limites da Graph (429/503) | Envios e miniaturas atrasam | `Retry-After`, `$batch` para miniaturas, prioridade baixa para a `/delta` |
| Flathub não dá acesso ao D-Bus do GOA | Sem token no Flatpak | O `.deb` é o alvo principal; no Flatpak o OneDrive fica só de leitura pelo GVfs se a permissão for recusada |
| Nomes internos são IDs | Ordenação e nomes de cópias errados | Resolvido no O1: no GVfs os nomes são os visíveis; na Graph usar sempre `name` e o ID só como chave |
| Sessão do GOA expira | Envios falham | Estado "Inicie sessão novamente"; a fila espera, não descarta |
| Edição simultânea noutro dispositivo | Perda de dados | `PUT` com `If-Match` pela Graph; conflito grava ao lado |
| Cache sem limite fixo enche o disco | Disco cheio, sistema instável | Margem de espaço livre verificada antes de cada transferência; libertação automática; fixar só transfere o que se abre; "Gerir espaço" |
| Processo morto com envios pendentes | Alteração só local | Diário SQLite; retoma no arranque; ficheiros pendentes nunca saem da cache |
| Ecrã inicial atrasa o arranque | Meta de 150 ms | Não construído quando há ficheiro; preenchido depois do primeiro frame |
| Página "Pasta na nuvem" crescer para galeria | Contra o "sem gestão de biblioteca" | Âmbito fechado: navegar, abrir e fixar |

## Decisões em aberto

- [x] Integração pelas Contas online, sem login próprio nem registo de app na Microsoft
- [x] Ecrã inicial com a secção "Na nuvem", sem barra lateral
- [x] Ao clicar numa conta ou pasta: página própria "Pasta na nuvem" (não o `gtk::FileDialog`)
- [x] Mudanças remotas: pela `/delta` da Graph nas pastas fixadas e por um `GET` do item ao abrir uma foto (a revalidação só pelo GVfs, escolhida antes do O1, não funciona: cache de 60 s, monitor só local, ~0,5 s por pasta)
- [x] Limite da cache: o espaço em disco, com uma margem de espaço livre (por omissão 5%, no mínimo 1 GB)
- [x] Fixar uma pasta inclui as subpastas, mas só transfere o que se abre e o que é recente (fotos abertas recentemente e fotos novas)
- [x] Janela das fotos novas: 30 dias por omissão, ajustável em GSettings; o custo de as descobrir fica resolvido pela `/delta` (o GVfs levava ~0,5 s por pasta)
- [x] Intervalo da `/delta` com o Optic aberto: 5 minutos (além de ao abrir uma pasta, no arranque e em "Atualizar"), com prioridade baixa e pausado em ligação limitada
- [x] Primeira versão só com o OneDrive; Google Drive, Nextcloud e outras contas ficam para depois
- [x] Margem de espaço livre: 5% do disco, no mínimo 1 GB, ajustável em GSettings; revista só se as medições do O2 mostrarem um problema
- [x] **Acesso ao OneDrive depois do O1: modelo híbrido.** GVfs para ler, listar e renomear; Microsoft Graph com o token do GOA para envios condicionais (`If-Match` com o cTag), `/delta`, cTag fresco e miniaturas grandes (ver [modelo híbrido](#modelo-híbrido)). A alternativa "tudo pela Graph" foi posta de lado para manter o GVfs, que o GNOME já dá, no caminho de leitura
- [x] Cliente HTTP: `soup3` 0.8 com a `libsoup-3.0` do Debian (a 0.9 exige Rust 1.92)
