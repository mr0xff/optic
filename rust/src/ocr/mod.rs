//! Porta de src/ocr/engine.py: contrato TextBox e trait OcrEngine.
#![allow(dead_code)]

/// Palavras abaixo deste limiar são descartadas pelo motor.
pub const MIN_CONFIDENCE: f32 = 0.4;

#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub quad: [(f32, f32); 4],
    pub block: u32,
    pub line: u32,
    pub word: u32,
    pub confidence: f32,
}

pub trait OcrEngine {
    fn recognize(&self, path: &std::path::Path) -> Result<Vec<TextBox>, Box<dyn std::error::Error>>;
}
