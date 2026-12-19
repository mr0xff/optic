//! Porta de src/folder.py: imagens de uma pasta por ordem de nome natural.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub const IMAGE_SUFFIXES: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "tif", "tiff", "bmp"];

/// Compara nomes por ordem natural ('img2' < 'img10'), sem distinguir maiúsculas.
/// Números de qualquer comprimento (sem overflow): compara-se o comprimento
/// sem zeros à esquerda e depois os dígitos.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (ka, kb) = (natural_key(a), natural_key(b));
    ka.cmp(&kb)
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Num(usize, String), // (comprimento sem zeros à esquerda, dígitos sem zeros)
    Text(String),
}

fn natural_key(name: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut chars = name.chars().peekable();
    while let Some(&c) = chars.peek() {
        let digit = c.is_ascii_digit();
        let mut run = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() != digit {
                break;
            }
            run.push(c);
            chars.next();
        }
        if digit {
            let trimmed = run.trim_start_matches('0').to_string();
            parts.push(Part::Num(trimmed.len(), trimmed));
        } else {
            parts.push(Part::Text(run.to_lowercase()));
        }
    }
    parts
}

pub fn is_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_SUFFIXES.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Imagens de `folder` ordenadas por nome natural (sem ficheiros ocultos).
pub fn list_images(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)?
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && is_image_name(&name) && e.file_type().map(|t| t.is_file()).unwrap_or(false)
        })
        .map(|e| e.path())
        .collect();
    sort_natural(&mut entries);
    Ok(entries)
}

pub fn sort_natural(paths: &mut [PathBuf]) {
    paths.sort_by(|a, b| {
        natural_cmp(
            &a.file_name().unwrap_or_default().to_string_lossy(),
            &b.file_name().unwrap_or_default().to_string_lossy(),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = vec!["img10.jpg", "IMG2.jpg", "img1.jpg", "foto.png", "img2a.jpg", "20.jpg", "3.jpg"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["3.jpg", "20.jpg", "foto.png", "img1.jpg", "IMG2.jpg", "img2a.jpg", "img10.jpg"]);
        assert_eq!(natural_cmp("a99999999999999999999999", "a100000000000000000000000"), Ordering::Less);
    }

    #[test]
    fn list_images_filters_and_sorts() {
        let dir = std::env::temp_dir().join(format!("optic-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["b10.JPG", "b2.png", "notas.txt", ".oculta.jpg", "a.webp"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        std::fs::create_dir_all(dir.join("pasta.jpg")).unwrap();
        let names: Vec<String> = list_images(&dir)
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["a.webp", "b2.png", "b10.JPG"]);
    }
}
