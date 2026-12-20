//! Contrato TextBox e trait OcrEngine.

pub mod image;
pub mod options;
pub mod regions;
pub mod service;
pub mod tesseract;

use std::fmt;
use std::path::Path;

/// Limiar de confiança por omissão (ajustável em `OcrOptions::min_confidence`).
/// As palavras abaixo do limiar são descartadas pelo motor, não pela interface.
pub const MIN_CONFIDENCE: f32 = 0.4;

pub use options::OcrOptions;

/// Uma palavra, em coordenadas de pixel da imagem já orientada (EXIF aplicado).
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// 4 cantos, para texto inclinado.
    pub quad: [(f32, f32); 4],
    /// Ordem de leitura: bloco → linha → palavra.
    pub block: u32,
    pub line: u32,
    pub word: u32,
    /// 0.0–1.0
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OcrError {
    /// Falha com mensagem para o utilizador.
    Failed(String),
    /// Interrompido por `cancel()`.
    Cancelled,
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OcrError::Failed(msg) => f.write_str(msg),
            OcrError::Cancelled => f.write_str("cancelado"),
        }
    }
}

impl std::error::Error for OcrError {}

/// Resposta a um pedido `(image_id, caminho)`.
#[derive(Debug, Clone)]
pub struct OcrResult {
    /// Repetido do pedido, para descartar resultados obsoletos.
    pub image_id: u64,
    pub boxes: std::sync::Arc<Vec<TextBox>>,
    pub error: Option<String>,
    pub elapsed_ms: f64,
    pub cached: bool,
}

pub trait OcrEngine: Send + Sync {
    /// Palavras em ordem de leitura, já filtradas por confiança, em
    /// coordenadas da imagem com a orientação EXIF aplicada.
    fn recognize(&self, path: &Path) -> Result<Vec<TextBox>, OcrError>;

    /// Interrompe o `recognize()` em curso (chamável de qualquer thread).
    fn cancel(&self) {}
}

pub fn create_engine(options: &OcrOptions) -> Result<Box<dyn OcrEngine>, OcrError> {
    match options.engine.as_str() {
        "tesseract" => Ok(Box::new(tesseract::TesseractEngine::with_options(options)?)),
        "rapidocr" => Err(OcrError::Failed("motor RapidOCR ainda não implementado".into())),
        other => Err(OcrError::Failed(format!("motor de OCR desconhecido: {other}"))),
    }
}
