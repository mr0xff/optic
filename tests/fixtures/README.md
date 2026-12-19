# Fixtures de OCR

Imagens com texto conhecido e o resultado esperado, usadas pelos testes Python e Rust.
São geradas por [generate.py](generate.py) (`python3 tests/fixtures/generate.py`) e ficam no
repositório, para que as duas implementações testem exatamente os mesmos ficheiros.

Cada caso é um `nome.json` que aponta para a imagem:

```json
{"image": "nome.png", "languages": "por+eng", "words": ["palavra", "..."],
 "min_ratio": 0.9, "max_seconds": 3.0, "oriented_size": [1600, 1200]}
```

`words` lista as palavras em ordem de leitura (bloco → linha → palavra); `min_ratio` é a fração
mínima de coincidência (`difflib.SequenceMatcher`). `max_seconds` e `oriented_size` são opcionais.

| Caso | O que verifica |
| --- | --- |
| `pagina-a4` | Página A4 a 300 dpi (2480×3508), texto a ~11 pt; tempo ≤ 3 s |
| `aviso-exif6` | Foto gravada deitada com orientação EXIF 6; as caixas têm de vir em coordenadas da imagem direita (1600×1200) |
| `inclinado` | Texto rodado 4° |
