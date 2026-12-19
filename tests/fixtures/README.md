# Fixtures de OCR

Imagens com texto conhecido e o resultado esperado, usadas por `rust/tests/fixtures.rs`.
São geradas por [generate.py](generate.py) (`python3 tests/fixtures/generate.py`, precisa de
`python3-cairo` e `gir1.2-gdkpixbuf-2.0`) e ficam no repositório: só é preciso voltar a gerá-las se o texto ou o formato mudar.

Cada caso é um `nome.json` que aponta para a imagem:

```json
{"image": "nome.png", "languages": "por+eng", "words": ["palavra", "..."],
 "min_ratio": 0.9, "max_seconds": 3.0, "oriented_size": [1600, 1200]}
```

`words` lista as palavras em ordem de leitura (bloco → linha → palavra); `min_ratio` é a fração
mínima de coincidência (`difflib.SequenceMatcher`). `max_seconds` e `oriented_size` são opcionais; `max_seconds` não é verificado com
`OPTIC_TEST_NO_TIMING=1`, que o build do pacote Debian define (`debian/rules`).

| Caso | O que verifica |
| --- | --- |
| `pagina-a4` | Página A4 a 300 dpi (2480×3508), texto a ~11 pt; tempo ≤ 3 s |
| `aviso-exif6` | Foto gravada deitada com orientação EXIF 6; as caixas têm de vir em coordenadas da imagem direita (1600×1200) |
| `inclinado` | Texto rodado 4° |
| `cartao-foto` | Foto (1500×2000) de um cartão com dados inventados: texto pequeno e escuro sobre um padrão colorido, desfocado e em JPEG de qualidade 50 |
| `cartao-mesa` | Foto de um cartão escuro e nítido (dados inventados) sobre uma mesa clara: um limiar global deixa o cartão todo preto e só o limiar adaptativo o lê |
