//! Testes do motor de OCR contra as fixtures de tests/fixtures (ver o README de lá).

use std::path::{Path, PathBuf};
use std::time::Instant;

use optic::ocr::tesseract::TesseractEngine;
use optic::ocr::{OcrEngine, MIN_CONFIDENCE};
use serde_json::Value;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures")
}

/// Com `OPTIC_TEST_NO_TIMING` (build do pacote), os tempos não são verificados:
/// numa máquina ocupada o OCR fica mais lento sem estar errado.
fn check_timing() -> bool {
    std::env::var_os("OPTIC_TEST_NO_TIMING").is_none()
}

fn has_tesseract() -> bool {
    std::process::Command::new("tesseract").arg("--version").output().is_ok()
}

/// Rácio de semelhança entre sequências, como difflib.SequenceMatcher.ratio()
/// (2·M / (|a|+|b|), com M = palavras da maior subsequência comum).
fn ratio(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 0..a.len() {
        for j in 0..b.len() {
            dp[i + 1][j + 1] = if a[i] == b[j] { dp[i][j] + 1 } else { dp[i][j + 1].max(dp[i + 1][j]) };
        }
    }
    2.0 * dp[a.len()][b.len()] as f64 / (a.len() + b.len()) as f64
}

#[test]
fn fixtures() {
    if !has_tesseract() {
        eprintln!("tesseract não instalado: teste ignorado");
        return;
    }
    let mut specs: Vec<PathBuf> = std::fs::read_dir(fixtures_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    specs.sort();
    assert!(!specs.is_empty(), "sem fixtures em tests/fixtures");

    for spec_path in specs {
        let spec: Value = serde_json::from_str(&std::fs::read_to_string(&spec_path).unwrap()).unwrap();
        let image = fixtures_dir().join(spec["image"].as_str().unwrap());
        let langs = spec["languages"].as_str().unwrap_or("por+eng");
        let engine = TesseractEngine::new(langs).unwrap();
        let start = Instant::now();
        let boxes = engine.recognize(&image).unwrap();
        let elapsed = start.elapsed().as_secs_f64();
        let name = image.file_name().unwrap().to_string_lossy();

        assert!(boxes.iter().all(|b| b.confidence >= MIN_CONFIDENCE), "{name}");
        let got: Vec<String> = boxes.iter().map(|b| b.text.clone()).collect();
        let want: Vec<String> = spec["words"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
        let r = ratio(&got, &want);
        let min_ratio = spec["min_ratio"].as_f64().unwrap_or(0.9);
        assert!(r >= min_ratio, "{name}: rácio {r:.3} < {min_ratio}: {got:?}");
        // Palavras que têm de aparecer todas (ex.: os preços de uma coluna isolada).
        if let Some(required) = spec["required"].as_array() {
            let missing: Vec<&str> = required.iter().map(|w| w.as_str().unwrap()).filter(|w| !got.iter().any(|g| g == w)).collect();
            assert!(missing.is_empty(), "{name}: faltam {missing:?}: {got:?}");
        }
        if let Some(max) = spec["max_seconds"].as_f64().filter(|_| check_timing()) {
            assert!(elapsed <= max, "{name}: {elapsed:.2} s > {max} s");
        }
        if let Some(size) = spec["oriented_size"].as_array() {
            let (w, h) = (size[0].as_f64().unwrap() as f32, size[1].as_f64().unwrap() as f32);
            for b in &boxes {
                assert!(b.x >= 0.0 && b.x + b.w <= w && b.y >= 0.0 && b.y + b.h <= h, "{name}: {b:?}");
            }
        }
        let order: Vec<(u32, u32, u32)> = boxes.iter().map(|b| (b.block, b.line, b.word)).collect();
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(order, sorted, "{name}: ordem de leitura");
        eprintln!("{name}: {} palavras, rácio {r:.3}, {elapsed:.2} s", boxes.len());
    }
}

#[test]
fn exif_boxes_are_in_oriented_coordinates() {
    if !has_tesseract() {
        return;
    }
    let boxes = TesseractEngine::new("por+eng").unwrap().recognize(&fixtures_dir().join("aviso-exif6.jpg")).unwrap();
    let first = &boxes[0];
    assert_eq!(first.text, "SAÍDA");
    assert!((first.x - 170.0).abs() < 30.0 && (first.y - 250.0).abs() < 40.0, "{first:?}");
}

/// Todas as combinações de tipo de texto e precisão (Preferências) cumprem o
/// contrato: ordem de leitura, confiança mínima, caixas dentro da imagem
/// orientada, e o aviso EXIF 6 lido por inteiro (exceto "Rápida" + "Disperso",
/// que pode perder palavras).
#[test]
fn every_option_keeps_the_contract() {
    use optic::ocr::options::{Accuracy, Layout};
    use optic::ocr::OcrOptions;
    if !has_tesseract() {
        return;
    }
    let image = fixtures_dir().join("aviso-exif6.jpg");
    let spec: Value = serde_json::from_str(&std::fs::read_to_string(fixtures_dir().join("aviso-exif6.json")).unwrap()).unwrap();
    let want: Vec<String> = spec["words"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect();
    let size = spec["oriented_size"].as_array().unwrap();
    let (w, h) = (size[0].as_f64().unwrap() as f32, size[1].as_f64().unwrap() as f32);
    for layout in Layout::ALL {
        for accuracy in Accuracy::ALL {
            let options = OcrOptions { layout, accuracy, min_confidence: 0.5, ..OcrOptions::default() };
            let boxes = TesseractEngine::with_options(&options).unwrap().recognize(&image).unwrap();
            let label = format!("{} + {}", layout.id(), accuracy.id());
            let order: Vec<(u32, u32, u32)> = boxes.iter().map(|b| (b.block, b.line, b.word)).collect();
            let mut sorted = order.clone();
            sorted.sort();
            assert_eq!(order, sorted, "{label}: ordem de leitura");
            assert!(boxes.iter().all(|b| b.confidence >= 0.5), "{label}");
            assert!(boxes.iter().all(|b| b.x >= 0.0 && b.x + b.w <= w && b.y >= 0.0 && b.y + b.h <= h), "{label}");
            let got: Vec<String> = boxes.iter().map(|b| b.text.clone()).collect();
            let min_ratio = if (layout, accuracy) == (Layout::Sparse, Accuracy::Fast) { 0.6 } else { 0.95 };
            let r = ratio(&got, &want);
            assert!(r >= min_ratio, "{label}: rácio {r:.3}: {got:?}");
            if layout == Layout::Sparse {
                assert!(boxes.iter().all(|b| b.block == 1), "{label}: um só bloco");
            }
        }
    }
}
