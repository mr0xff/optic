//! Porta de src/ocr/tesseract.py: chama o binário `tesseract` com saída TSV.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use super::image::{prepare, PreparedImage};
use super::{OcrEngine, OcrError, TextBox, MIN_CONFIDENCE};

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
/// `scale` é a escala da imagem dada ao OCR em relação à imagem orientada.
pub fn parse_tsv(tsv: &str, scale: f32) -> Result<Vec<TextBox>, OcrError> {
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
        if text.is_empty() || confidence < MIN_CONFIDENCE {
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
    pid: Option<u32>,
    cancelled: bool,
}

pub struct TesseractEngine {
    pub languages: String,
    pub threads: usize,
    running: Mutex<Running>,
}

impl TesseractEngine {
    pub fn new(languages: &str) -> Result<Self, OcrError> {
        if which("tesseract").is_none() {
            return Err(OcrError::Failed(
                "o programa tesseract não está instalado (apt install tesseract-ocr)".into(),
            ));
        }
        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Ok(Self {
            languages: usable_languages(languages, installed_languages())?,
            // Deixa pelo menos um núcleo livre para a interface.
            threads: cpus.saturating_sub(1).clamp(1, 4),
            running: Mutex::new(Running::default()),
        })
    }

    pub fn recognize_prepared(&self, image: &PreparedImage) -> Result<Vec<TextBox>, OcrError> {
        let source = image.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "stdin".into());
        let mut cmd = if which("nice").is_some() {
            let mut c = Command::new("nice");
            c.args(["-n", "10", "tesseract"]);
            c
        } else {
            Command::new("tesseract")
        };
        cmd.args([source.as_str(), "stdout", "-l", &self.languages, "--psm", "3", "tsv"])
            .env("OMP_THREAD_LIMIT", self.threads.to_string())
            .stdin(if image.data.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = {
            let mut running = self.running.lock().unwrap();
            let child = cmd.spawn().map_err(|e| OcrError::Failed(format!("não foi possível correr o tesseract: {e}")))?;
            running.pid = Some(child.id());
            running.cancelled = false;
            child
        };
        // Escrever a imagem numa thread à parte para nunca bloquear com os pipes cheios.
        let writer = match (child.stdin.take(), image.data.clone()) {
            (Some(mut stdin), Some(data)) => Some(std::thread::spawn(move || {
                let _ = stdin.write_all(&data);
            })),
            _ => None,
        };
        let output = child.wait_with_output();
        if let Some(w) = writer {
            let _ = w.join();
        }
        let cancelled = {
            let mut running = self.running.lock().unwrap();
            running.pid = None;
            std::mem::take(&mut running.cancelled)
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
        parse_tsv(&String::from_utf8_lossy(&output.stdout), image.scale)
    }
}

impl OcrEngine for TesseractEngine {
    fn recognize(&self, path: &Path) -> Result<Vec<TextBox>, OcrError> {
        let image = prepare(path, super::image::MAX_OCR_PIXELS)?;
        self.recognize_prepared(&image)
    }

    fn cancel(&self) {
        let mut running = self.running.lock().unwrap();
        if let Some(pid) = running.pid {
            running.cancelled = true;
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
    use super::*;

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
        let boxes = parse_tsv(&tsv, 1.0).unwrap();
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
        let b = &parse_tsv(&tsv, 0.5).unwrap()[0];
        assert_eq!((b.x, b.y, b.w, b.h), (20.0, 40.0, 60.0, 80.0));
    }

    #[test]
    fn empty_output() {
        assert!(parse_tsv("", 1.0).unwrap().is_empty());
        assert!(parse_tsv(HEADER, 1.0).unwrap().is_empty());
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
