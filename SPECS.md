Aqui está o guia definitivo para o Optic, desenhado especificamente para a rota Python (PyGObject) → Rust (gtk4-rs), mantendo o foco em substituir o leitor padrão do Debian com arranque instantâneo e uma camada de seleção de texto nativa.

1. A Stack Tecnológica (Alinhada para Migração)

Para que a passagem de Python para Rust seja apenas uma tradução direta de lógica e não uma reescrita da aplicação, toda a base visual e de sistema deve assentar nas mesmas bibliotecas C subjacentes:
• Interface Gráfica: GTK4 + Libadwaita (via PyGObject em Python e gtk4-rs + libadwaita-rs em Rust). Garante o visual nativo do GNOME/Debian e suporte a gestos de touchpad (pinça para zoom, deslizar para mudar de foto).
• Definição de UI: Blueprint (.blp) compilado para XML .ui do GTK. Os ficheiros de interface criados na fase Python serão 100% reutilizados no projeto Rust sem alterar uma linha.
• Motor de OCR: ONNX Runtime (RapidOCR) ou Tesseract. Ambos têm suporte idêntico em Python (rapidocr-onnxruntime / pytesseract) e em Rust (ort / tesseract-rs).
• Sistema de Build: Meson. É o padrão oficial para apps GTK/GNOME, suporta nativamente Python, Rust, compilação de Blueprint e empacotamento .deb ou Flatpak.

2. Arquitetura do Optic

O sistema divide-se em quatro componentes desacoplados para garantir velocidade e facilidade de migração:
1. Shell & Galeria (window / gallery): Gere a janela principal, barra superior transparente (HeaderBar), navegação entre imagens da mesma pasta (setas esquerda/direita) e barra de miniaturas opcional.
2. Canvas de Imagem (viewer): Usa Gtk.Picture ou renderização via Gdk.Texture para exibir a imagem com aceleração por GPU, suportando zoom suave e arrasto.
3. Camada de Seleção OCR (ocr_overlay): Um Gtk.DrawingArea colocado exatamente por cima da imagem através de um Gtk.Overlay. Desenha os retângulos semitransparentes sobre as palavras detetadas, muda o cursor para o ícone de texto (text) e gere a seleção por arrasto do rato e atalhos (Ctrl+C, Ctrl+A).
4. Motor Assíncrono (ocr_engine): Corre numa thread separada para nunca congelar a interface. Recebe a imagem e devolve apenas uma estrutura simples: texto + coordenadas (x, y, largura, altura).

3. Regras de Ouro na Fase Python (Para não travar a migração)

Ao escrever o protótipo em Python, evite atalhos exclusivos do ecossistema Python que não têm equivalente direto em Rust:
• Não use Pillow (PIL) nem OpenCV para abrir imagens na UI. Carregue as imagens diretamente com Gdk.Texture.new_from_filename(). É mais rápido, usa menos RAM e o código em Rust será idêntico (gdk::Texture::from_filename()).
• Mantenha o ocr_engine isolado. O resto da aplicação não deve saber se o OCR vem do Tesseract ou do ONNX. O motor deve apenas devolver uma lista de objetos simples (TextBox(text, x, y, w, h)).
• Arranque em duas fases (Lazy Loading). Ao executar optic foto.jpg, a imagem tem de aparecer no ecrã em menos de 150ms. Só depois de o primeiro frame ser desenhado (ou quando o utilizador clicar no botão de texto) é que o motor de OCR é carregado em segundo plano.

4. Estrutura do Repositório (Pronta para Meson + Rust)

Organize o projeto desde o primeiro dia com a estrutura padrão do ecossistema GNOME:
Mostrar código
Transferir SVG do diagrama

5. Roadmap de Desenvolvimento

• Fase 1 — Visualizador Base (Python): Criar a janela Libadwaita que abre uma imagem passada por argumento, permite fazer zoom e navegar para a imagem seguinte/anterior da pasta.
• Fase 2 — Deteção e Desenho (Python): Integrar o OCR em background e desenhar retângulos nas coordenadas devolvidas, garantindo que acompanham perfeitamente o zoom e o redimensionamento da janela.
• Fase 3 — Interação Estilo Windows Photos (Python): Implementar a seleção de texto por clique e arrasto do rato (ordenando palavras por linhas e colunas), destaque azul nas palavras selecionadas e cópia para a área de transferência (Gdk.Clipboard).
• Fase 4 — Migração para Rust: Inicializar o projeto Cargo com gtk4 e libadwaita, ligar aos mesmos ficheiros .ui gerados pelo Blueprint e portar módulo a módulo (ocr_engine → ocr_overlay → viewer).
• Fase 5 — Empacotamento Debian: Gerar o pacote .deb (com cargo-deb ou dpkg-buildpackage) e registar os tipos MIME (image/jpeg, image/png, image/webp, etc.) para que o Optic possa ser definido como aplicação predefinida nas definições do Debian.

6. Dependências para começar hoje no Debian

Para preparar o ambiente de desenvolvimento Python + GTK4 + Blueprint no seu Debian:
bash
sudo apt update && sudo apt install -y \
  python3-gi python3-gi-cairo gir1.2-gtk-4.0 gir1.2-adw-1 \
  blueprint-compiler meson ninja-build tesseract-ocr tesseract-ocr-por
Use o código com cuidado.
Quer que eu gere agora os ficheiros iniciais do projeto (o window.blp e o esqueleto funcional em Python com a janela, a imagem e o overlay de seleção de texto) para testar já no seu Debian?
