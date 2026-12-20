//! Motor Tesseract: chama o binário `tesseract` com saída TSV.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use super::image::{prepare, PreparedImage};
use super::regions::{merge, stack, uncovered_text, unstack, Gray, Region};
use super::options::{Accuracy, Layout};
use super::{OcrEngine, OcrError, OcrOptions, TextBox};

const WORD_LEVEL: u32 = 5;

fn which(program: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths).map(|d| d.join(program)).find(|p| p.is_file())
    })
}

pub fn installed_languages() -> &'static [String] {
    static LANGS: OnceLock<Vec<String>> = OnceLock::new();
    LANGS.get_or_init(|| {
        Command::new("tesseract")
            .arg("--list-langs")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .skip(1)
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Mantém só os idiomas instalados; recorre a 'eng' (ou ao primeiro) se nenhum estiver.
pub fn usable_languages(requested: &str, available: &[String]) -> Result<String, OcrError> {
    let langs: Vec<&str> = requested.split('+').filter(|l| available.iter().any(|a| a == l)).collect();
    if !langs.is_empty() {
        return Ok(langs.join("+"));
    }
    if available.iter().any(|a| a == "eng") {
        return Ok("eng".into());
    }
    let mut others: Vec<&String> = available.iter().filter(|a| *a != "osd").collect();
    others.sort();
    others
        .first()
        .map(|s| s.to_string())
        .ok_or_else(|| OcrError::Failed("o Tesseract não tem nenhum idioma instalado".into()))
}

/// Converte a saída TSV do Tesseract em TextBox, em ordem de leitura.
/// `scale` é a escala da imagem dada ao OCR em relação à imagem orientada;
/// palavras com confiança abaixo de `min_confidence` são descartadas.
pub fn parse_tsv(tsv: &str, scale: f32, min_confidence: f32) -> Result<Vec<TextBox>, OcrError> {
    let mut lines = tsv.lines();
    let Some(header) = lines.next() else { return Ok(Vec::new()) };
    let header: Vec<&str> = header.split('\t').collect();
    let col = |name: &str| header.iter().position(|h| *h == name);
    let names = ["level", "block_num", "par_num", "line_num", "word_num", "left", "top", "width", "height", "conf", "text"];
    let mut idx = [0usize; 11];
    for (i, name) in names.iter().enumerate() {
        idx[i] = col(name).ok_or_else(|| OcrError::Failed("saída TSV do Tesseract inesperada".into()))?;
    }
    let [level, block_c, par_c, line_c, word_c, left, top, width, height, conf, text_c] = idx;

    let mut boxes = Vec::new();
    // O line_num do Tesseract recomeça em cada parágrafo; o contrato quer
    // linhas únicas dentro do bloco, por isso renumeramos por (bloco, par, linha).
    let mut line_ids: HashMap<(u32, u32, u32), u32> = HashMap::new();
    let mut lines_in_block: HashMap<u32, u32> = HashMap::new();
    let inv = 1.0 / scale;
    for row in lines {
        let cells: Vec<&str> = row.split('\t').collect();
        if cells.len() < header.len() || cells[level].parse::<u32>().ok() != Some(WORD_LEVEL) {
            continue;
        }
        let text = cells[text_c].trim();
        let confidence = cells[conf].parse::<f32>().unwrap_or(-1.0) / 100.0;
        if text.is_empty() || confidence < min_confidence {
            continue;
        }
        let num = |c: usize| cells[c].parse::<u32>().unwrap_or(0);
        let fnum = |c: usize| cells[c].parse::<f32>().unwrap_or(0.0) * inv;
        let block = num(block_c);
        let key = (block, num(par_c), num(line_c));
        let line = *line_ids.entry(key).or_insert_with(|| {
            let n = lines_in_block.entry(block).or_insert(0);
            *n += 1;
            *n - 1
        });
        let (x, y, w, h) = (fnum(left), fnum(top), fnum(width), fnum(height));
        boxes.push(TextBox {
            text: text.to_string(),
            x,
            y,
            w,
            h,
            quad: [(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
            block,
            line,
            word: num(word_c),
            confidence: confidence.min(1.0),
        });
    }
    Ok(boxes)
}

#[derive(Default)]
struct Running {
    pids: Vec<u32>,
    cancelled: bool,
}

/// Uma passagem do Tesseract: que imagem lhe dar e com que opções.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pass {
    /// Canal mais claro, limiar global (Otsu): o melhor para texto desfocado.
    Gray,
    /// Imagem a cores, limiar adaptativo (Sauvola): o melhor quando a iluminação
    /// ou o fundo variam muito (um cartão claro em cima de uma mesa, sombras).
    Adaptive,
}

/// Uma primeira passagem com pelo menos isto é aceite sem a segunda.
const GOOD_WORDS: usize = 20;
const GOOD_MEAN_CONFIDENCE: f32 = 0.9;

/// Palavras da passagem extra (`second_look`) precisam de mais confiança: as
/// regiões sem caixas também têm logótipos e padrões.
const EXTRA_MIN_CONFIDENCE: f32 = 0.6;

/// Uma palavra da passagem extra tem de ter uma letra, um algarismo ou um
/// símbolo de moeda/percentagem ("€" sozinho conta; "=—" das riscas de um
/// cartão não).
fn meaningful(text: &str) -> bool {
    text.chars().any(|c| c.is_alphanumeric() || "€$£¥¢%".contains(c))
}

fn good_enough(boxes: &[TextBox]) -> bool {
    boxes.len() >= GOOD_WORDS
        && boxes.iter().map(|b| b.confidence).sum::<f32>() / boxes.len() as f32 >= GOOD_MEAN_CONFIDENCE
}

/// Pontos de um resultado: Σ confiança × caracteres das palavras aceites. Lixo
/// (símbolos soltos, confiança baixa) quase não conta.
pub fn score(boxes: &[TextBox]) -> f32 {
    boxes.iter().map(|b| b.confidence * b.text.chars().count() as f32).sum()
}

/// Com `--psm 11` cada linha vem num bloco próprio, e a cópia separaria todas
/// as linhas com uma linha em branco. Junta tudo num bloco, com as linhas
/// renumeradas pela ordem da lista; os parágrafos continuam a ser separados
/// pelos intervalos verticais grandes (ver `selection`).
pub fn single_block(mut boxes: Vec<TextBox>) -> Vec<TextBox> {
    let mut last: Option<(u32, u32)> = None;
    let mut line = 0;
    for b in &mut boxes {
        let key = (b.block, b.line);
        if last.is_some_and(|k| k != key) {
            line += 1;
        }
        last = Some(key);
        b.block = 1;
        b.line = line;
    }
    boxes
}

pub struct TesseractEngine {
    pub languages: String,
    pub threads: usize,
    pub layout: Layout,
    pub accuracy: Accuracy,
    pub min_confidence: f32,
    running: Mutex<Running>,
}

impl TesseractEngine {
    /// Motor com as opções por omissão e estes idiomas.
    pub fn new(languages: &str) -> Result<Self, OcrError> {
        Self::with_options(&OcrOptions::with_languages(languages))
    }

    pub fn with_options(options: &OcrOptions) -> Result<Self, OcrError> {
        if which("tesseract").is_none() {
            return Err(OcrError::Failed(
                "o programa tesseract não está instalado (apt install tesseract-ocr)".into(),
            ));
        }
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Ok(Self {
            languages: usable_languages(&options.languages, installed_languages())?,
            threads: cpus.saturating_sub(1).clamp(1, 4),
            layout: options.layout,
            accuracy: options.accuracy,
            min_confidence: options.min_confidence,
            running: Mutex::new(Running::default()),
        })
    }

    /// Primeiro a passagem `Gray`; se o resultado for fraco, também a `Adaptive`,
    /// e fica a que tem mais pontos (com `Accuracy::Fast` só a `Gray`; com
    /// `Accuracy::Thorough` as duas sempre). Nenhuma das duas serve para todas as fotos: o
    /// limiar global perde cartões claros sobre fundos ainda mais claros (zero
    /// palavras), o adaptativo perde texto desfocado. Texto limpo (uma página, um
    /// documento digitalizado) fica com uma só passagem.
    ///
    /// No fim, `second_look` lê o texto que ficou sem caixas (colunas isoladas),
    /// exceto com `Accuracy::Fast`.
    pub fn recognize_prepared(&self, image: &PreparedImage) -> Result<Vec<TextBox>, OcrError> {
        self.running.lock().unwrap().cancelled = false;
        let mut boxes = self.best_pass(image)?;
        if self.accuracy != Accuracy::Fast {
            boxes = self.second_look(image, boxes)?;
        }
        if self.layout == Layout::Sparse {
            boxes = single_block(boxes);
        }
        Ok(boxes)
    }

    fn best_pass(&self, image: &PreparedImage) -> Result<Vec<TextBox>, OcrError> {
        let gray = self.run_pass(image, Pass::Gray);
        let enough = match self.accuracy {
            Accuracy::Fast => true,
            Accuracy::Balanced => matches!(&gray, Ok(boxes) if good_enough(boxes)),
            Accuracy::Thorough => false,
        };
        if enough || matches!(gray, Err(OcrError::Cancelled)) {
            return gray;
        }
        let adaptive = self.run_pass(image, Pass::Adaptive);
        match (gray, adaptive) {
            (_, Err(OcrError::Cancelled)) => Err(OcrError::Cancelled),
            (Ok(g), Ok(a)) => Ok(if score(&a) > score(&g) { a } else { g }),
            (Ok(only), Err(_)) | (Err(_), Ok(only)) => Ok(only),
            (Err(e), Err(_)) => Err(e),
        }
    }

    /// Procura linhas de texto sem caixas (ver `regions`), lê-as todas numa
    /// imagem só com `--psm 6` e junta as palavras às da primeira passagem. Sem
    /// regiões por ler não corre nada; se falhar fica o que já havia.
    fn second_look(&self, image: &PreparedImage, boxes: Vec<TextBox>) -> Result<Vec<TextBox>, OcrError> {
        let Some(gray) = Gray::from_pgm(&image.gray) else { return Ok(boxes) };
        let s = image.scale;
        let covered: Vec<Region> = boxes.iter().map(|b| Region { x: b.x * s, y: b.y * s, w: b.w * s, h: b.h * s }).collect();
        let regions = uncovered_text(&gray, &covered);
        if regions.is_empty() {
            return Ok(boxes);
        }
        let (pgm, tiles) = stack(&gray, &regions);
        let tsv = match self.run_tesseract(&pgm, &["--psm", "6"]) {
            Ok(tsv) => tsv,
            Err(OcrError::Cancelled) => return Err(OcrError::Cancelled),
            Err(_) => return Ok(boxes),
        };
        let min = EXTRA_MIN_CONFIDENCE.max(self.min_confidence);
        let Ok(found) = parse_tsv(&tsv, 1.0, min) else { return Ok(boxes) };
        let found = found.into_iter().filter(|b| meaningful(&b.text)).collect();
        // Pixels do OCR → imagem orientada.
        let extra = unstack(found, &tiles)
            .into_iter()
            .map(|mut b| {
                (b.x, b.y, b.w, b.h) = (b.x / s, b.y / s, b.w / s, b.h / s);
                b.quad = b.quad.map(|(x, y)| (x / s, y / s));
                b
            })
            .collect();
        Ok(merge(boxes, extra))
    }

    fn run_pass(&self, image: &PreparedImage, pass: Pass) -> Result<Vec<TextBox>, OcrError> {
        let psm = self.layout.psm();
        let (data, args): (&[u8], &[&str]) = match pass {
            Pass::Gray => (&image.gray, &["--psm", psm]),
            Pass::Adaptive => (&image.color, &["--psm", psm, "-c", "thresholding_method=2"]),
        };
        parse_tsv(&self.run_tesseract(data, args)?, image.scale, self.min_confidence)
    }

    /// Corre o tesseract com a imagem `data` (PGM/PPM) no stdin; devolve a TSV.
    fn run_tesseract(&self, data: &[u8], args: &[&str]) -> Result<String, OcrError> {
        let mut cmd = if which("nice").is_some() {
            let mut c = Command::new("nice");
            c.args(["-n", "10", "tesseract"]);
            c
        } else {
            Command::new("tesseract")
        };
        cmd.args(["stdin", "stdout", "-l", &self.languages]).args(args);
        cmd.arg("tsv")
            .env("OMP_THREAD_LIMIT", self.threads.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = {
            let mut running = self.running.lock().unwrap();
            if running.cancelled {
                return Err(OcrError::Cancelled);
            }
            let child = cmd.spawn().map_err(|e| OcrError::Failed(format!("não foi possível correr o tesseract: {e}")))?;
            running.pids.push(child.id());
            child
        };
        let pid = child.id();
        // Escrever a imagem numa thread à parte para nunca bloquear com os pipes cheios.
        let output = std::thread::scope(|scope| {
            if let Some(mut stdin) = child.stdin.take() {
                scope.spawn(move || {
                    let _ = stdin.write_all(data);
                });
            }
            child.wait_with_output()
        });
        let cancelled = {
            let mut running = self.running.lock().unwrap();
            running.pids.retain(|p| *p != pid);
            running.cancelled
        };
        if cancelled {
            return Err(OcrError::Cancelled);
        }
        let output = output.map_err(|e| OcrError::Failed(e.to_string()))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            let msg = err.trim().lines().last().map(str::to_string)
                .unwrap_or_else(|| format!("tesseract terminou com {}", output.status));
            return Err(OcrError::Failed(msg));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl OcrEngine for TesseractEngine {
    fn recognize(&self, path: &Path) -> Result<Vec<TextBox>, OcrError> {
        let image = prepare(path, super::image::MAX_OCR_PIXELS)?;
        self.recognize_prepared(&image)
    }

    fn cancel(&self) {
        let mut running = self.running.lock().unwrap();
        running.cancelled = true;
        for &pid in &running.pids {
            // SAFETY: kill(2) só envia um sinal. O pid é de um filho nosso; entre o fim
            // de wait_with_output e a limpeza do pid há uma janela de microssegundos
            // em que o pid já foi recolhido, mas a sua reutilização aí é improvável.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn extra_words_need_letters_digits_or_currency() {
        for ok in ["3,20", "€", "Total", "15%", "£4"] {
            assert!(meaningful(ok), "{ok}");
        }
        for noise in ["=—", "=", "|", "—~"] {
            assert!(!meaningful(noise), "{noise}");
        }
    }

    #[test]
    fn score_prefers_confident_text_over_noise() {
        let word = |text: &str, confidence: f32| TextBox {
            text: text.into(), x: 0.0, y: 0.0, w: 1.0, h: 1.0, quad: [(0.0, 0.0); 4],
            block: 1, line: 0, word: 1, confidence,
        };
        let text = [word("DRIVING", 0.95), word("LICENCE", 0.93)];
        let noise = [word("|", 0.5), word("a", 0.45), word("Ys", 0.6), word("1", 0.5), word("ES", 0.55)];
        assert!(score(&text) > score(&noise));
        assert_eq!(score(&[]), 0.0);
    }

    use super::*;
    use crate::ocr::MIN_CONFIDENCE;

    #[test]
    fn sparse_blocks_become_lines_of_one_block() {
        let word = |block, line, word| TextBox {
            text: "x".into(), x: 0.0, y: 0.0, w: 1.0, h: 1.0, quad: [(0.0, 0.0); 4],
            block, line, word, confidence: 0.9,
        };
        let boxes = vec![word(1, 0, 1), word(1, 0, 2), word(2, 0, 1), word(3, 0, 1), word(3, 1, 1)];
        let order: Vec<(u32, u32, u32)> = single_block(boxes).iter().map(|b| (b.block, b.line, b.word)).collect();
        assert_eq!(order, [(1, 0, 1), (1, 0, 2), (1, 1, 1), (1, 2, 1), (1, 3, 1)]);
    }

    #[test]
    fn min_confidence_is_configurable() {
        let tsv = [
            HEADER.to_string(),
            row((5, 1, 1, 1, 1, 10, 20, 30, 10, 55.0, "talvez")),
            row((5, 1, 1, 1, 2, 50, 20, 40, 10, 92.0, "certo")),
        ]
        .join("\n");
        let texts = |min| parse_tsv(&tsv, 1.0, min).unwrap().into_iter().map(|b| b.text).collect::<Vec<_>>();
        assert_eq!(texts(0.4), ["talvez", "certo"]);
        assert_eq!(texts(0.6), ["certo"]);
    }

    const HEADER: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext";

    fn row(v: (u32, u32, u32, u32, u32, i32, i32, i32, i32, f32, &str)) -> String {
        format!("{}\t1\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", v.0, v.1, v.2, v.3, v.4, v.5, v.6, v.7, v.8, v.9, v.10)
    }

    #[test]
    fn words_filtered_and_lines_renumbered_per_block() {
        let tsv = [
            HEADER.to_string(),
            row((1, 0, 0, 0, 0, 0, 0, 500, 500, -1.0, "")),
            row((5, 1, 1, 1, 1, 10, 20, 30, 10, 96.5, "Olá")),
            row((5, 1, 1, 1, 2, 50, 20, 40, 10, 91.0, "mundo")),
            row((5, 1, 1, 1, 3, 95, 20, 5, 10, 12.0, "~")),
            row((5, 1, 1, 1, 4, 99, 20, 5, 10, 95.0, "   ")),
            row((5, 1, 2, 1, 1, 10, 40, 30, 10, 90.0, "segundo")),
            row((5, 2, 1, 1, 1, 10, 80, 30, 10, 90.0, "bloco")),
        ]
        .join("\n");
        let boxes = parse_tsv(&tsv, 1.0, MIN_CONFIDENCE).unwrap();
        let texts: Vec<&str> = boxes.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["Olá", "mundo", "segundo", "bloco"]);
        let order: Vec<(u32, u32, u32)> = boxes.iter().map(|b| (b.block, b.line, b.word)).collect();
        assert_eq!(order, [(1, 0, 1), (1, 0, 2), (1, 1, 1), (2, 0, 1)]);
        assert!((boxes[0].confidence - 0.965).abs() < 1e-6);
        assert_eq!(boxes[0].quad, [(10.0, 20.0), (40.0, 20.0), (40.0, 30.0), (10.0, 30.0)]);
    }

    #[test]
    fn scale_maps_back_to_oriented_image() {
        let tsv = format!("{HEADER}\n{}", row((5, 1, 1, 1, 1, 10, 20, 30, 40, 90.0, "x")));
        let b = &parse_tsv(&tsv, 0.5, MIN_CONFIDENCE).unwrap()[0];
        assert_eq!((b.x, b.y, b.w, b.h), (20.0, 40.0, 60.0, 80.0));
    }

    #[test]
    fn empty_output() {
        assert!(parse_tsv("", 1.0, MIN_CONFIDENCE).unwrap().is_empty());
        assert!(parse_tsv(HEADER, 1.0, MIN_CONFIDENCE).unwrap().is_empty());
    }

    #[test]
    fn languages_fallback() {
        let available = vec!["eng".to_string(), "osd".to_string(), "por".to_string()];
        assert_eq!(usable_languages("por+eng", &available).unwrap(), "por+eng");
        assert_eq!(usable_languages("deu+por", &available).unwrap(), "por");
        assert_eq!(usable_languages("deu", &available).unwrap(), "eng");
        assert!(usable_languages("deu", &["osd".to_string()]).is_err());
    }
}
