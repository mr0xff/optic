# Fixtures de OCR

Imagens com texto conhecido e o resultado esperado, usadas por `rust/tests/fixtures.rs`.
São geradas por [generate.py](generate.py) (`python3 tests/fixtures/generate.py`, ou só algumas com
`python3 tests/fixtures/generate.py menu-precos`; precisa de
`python3-cairo` e `gir1.2-gdkpixbuf-2.0`) e ficam no repositório: só é preciso voltar a gerá-las se o texto ou o formato mudar.

Cada caso é um `nome.json` que aponta para a imagem:

```json
{"image": "nome.png", "languages": "por+eng", "words": ["palavra", "..."],
 "min_ratio": 0.9, "max_seconds": 3.0, "oriented_size": [1600, 1200], "required": ["3,20"]}
```

`words` lista as palavras em ordem de leitura (bloco → linha → palavra); `min_ratio` é a fração
mínima de coincidência (`difflib.SequenceMatcher`). `max_seconds`, `oriented_size` e `required` (palavras que têm de aparecer todas) são opcionais; `max_seconds` não é verificado com
`OPTIC_TEST_NO_TIMING=1`, que o build do pacote Debian define (`debian/rules`).

| Caso | O que verifica |
| --- | --- |
| `pagina-a4` | Página A4 a 300 dpi (2480×3508), texto a ~11 pt; tempo ≤ 3 s |
| `aviso-exif6` | Foto gravada deitada com orientação EXIF 6; as caixas têm de vir em coordenadas da imagem direita (1600×1200) |
| `inclinado` | Texto rodado 4° |
| `cartao-foto` | Foto (1500×2000) de um cartão com dados inventados: texto pequeno e escuro sobre um padrão colorido, desfocado e em JPEG de qualidade 50 |
| `menu-precos` | Foto (3000×2000) de um menu numa folha clara: pratos à esquerda e preços alinhados à direita, ~800 px depois. O `--psm 3` deita fora a coluna dos preços e lê mal algarismos grandes; a segunda leitura (`rust/src/ocr/regions.rs`) tem de os trazer todos (`required`), cada um na linha do seu prato |
| `cartao-mesa` | Foto de um cartão escuro e nítido (dados inventados) sobre uma mesa clara: um limiar global deixa o cartão todo preto e só o limiar adaptativo o lê |
