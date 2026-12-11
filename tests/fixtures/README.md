# Fixtures de OCR

Imagens com texto conhecido e o resultado esperado, usadas pelos testes Python e Rust.

Cada caso é um par com o mesmo nome base:

- `nome.png` (ou `.jpg`, `.tiff`, …): a imagem
- `nome.json`: `{"languages": "por+eng", "words": ["palavra", "..."], "min_ratio": 0.9}`

`words` lista as palavras em ordem de leitura (bloco → linha → palavra).
Incluir pelo menos: uma página A4 a 300 dpi, uma foto de telemóvel com orientação EXIF
diferente de 1 e um caso com texto inclinado.
