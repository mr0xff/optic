//! Mudar o nome da imagem aberta sem mexer na extensão (como no Fotos do
//! Windows). Sem GTK: validação e `rename` testáveis à parte.
//!
//! A mudança nunca substitui outro ficheiro: usa `renameat2(RENAME_NOREPLACE)`,
//! que falha de forma atómica se o destino já existir.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Comprimento máximo de um nome de ficheiro em bytes (NAME_MAX).
const NAME_MAX: usize = 255;

#[derive(Debug, Clone, PartialEq)]
pub enum RenameError {
    Empty,
    Slash,
    LeadingDot,
    Control,
    TooLong,
    Exists(String),
    Failed(String),
}

impl std::fmt::Display for RenameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenameError::Empty => write!(f, "O nome não pode ficar vazio"),
            RenameError::Slash => write!(f, "O nome não pode ter «/»"),
            RenameError::LeadingDot => write!(f, "O nome não pode começar por um ponto"),
            RenameError::Control => write!(f, "O nome não pode ter caracteres de controlo"),
            RenameError::TooLong => write!(f, "O nome é demasiado longo"),
            RenameError::Exists(name) => write!(f, "Já existe um ficheiro chamado «{name}»"),
            RenameError::Failed(msg) => write!(f, "Não foi possível mudar o nome: {msg}"),
        }
    }
}

/// Divide o nome em (nome, extensão com o ponto): `foto.jpeg` → (`foto`, `.jpeg`).
/// Só a última extensão fica fixa; um ficheiro sem extensão edita-se todo.
pub fn split_name(path: &Path) -> (String, String) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match path.extension() {
        Some(ext) if !name.starts_with('.') || name[1..].contains('.') => {
            let ext = format!(".{}", ext.to_string_lossy());
            (name[..name.len() - ext.len()].to_string(), ext)
        }
        _ => (name, String::new()),
    }
}

/// Caminho com o nome novo `stem` e a extensão de `path`. Os espaços nas pontas
/// são retirados.
pub fn target(path: &Path, stem: &str) -> Result<PathBuf, RenameError> {
    let stem = stem.trim();
    if stem.is_empty() {
        return Err(RenameError::Empty);
    }
    if stem.contains('/') {
        return Err(RenameError::Slash);
    }
    if stem.starts_with('.') {
        // Ficaria oculto e fora da lista da pasta.
        return Err(RenameError::LeadingDot);
    }
    if stem.chars().any(char::is_control) {
        return Err(RenameError::Control);
    }
    let (_, ext) = split_name(path);
    let name = format!("{stem}{ext}");
    if name.len() > NAME_MAX {
        return Err(RenameError::TooLong);
    }
    Ok(path.with_file_name(name))
}

/// Muda o nome de `path` para `stem` + a mesma extensão e devolve o caminho
/// novo. Um nome igual não faz nada.
pub fn rename_keep_extension(path: &Path, stem: &str) -> Result<PathBuf, RenameError> {
    let dest = target(path, stem)?;
    if dest == path {
        return Ok(dest);
    }
    rename_no_replace(path, &dest)?;
    Ok(dest)
}

fn rename_no_replace(from: &Path, to: &Path) -> Result<(), RenameError> {
    let exists = || RenameError::Exists(to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    // Só muda a capitalização num sistema de ficheiros que não a distingue
    // (ex.: FAT de uma pen): o "destino" é o próprio ficheiro.
    if same_file(from, to) {
        return std::fs::rename(from, to).map_err(|e| RenameError::Failed(e.to_string()));
    }
    let (Ok(a), Ok(b)) = (CString::new(from.as_os_str().as_bytes()), CString::new(to.as_os_str().as_bytes())) else {
        return Err(RenameError::Control);
    };
    let r = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) };
    if r == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::EEXIST) => Err(exists()),
        // Sistemas de ficheiros sem RENAME_NOREPLACE: verifica e muda.
        Some(libc::EINVAL) | Some(libc::ENOSYS) => {
            if to.symlink_metadata().is_ok() {
                return Err(exists());
            }
            std::fs::rename(from, to).map_err(|e| RenameError::Failed(e.to_string()))
        }
        _ => Err(RenameError::Failed(err.to_string())),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("optic-rename-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn splits_only_the_last_extension() {
        let s = |p: &str| split_name(Path::new(p));
        assert_eq!(s("/a/foto.jpeg"), ("foto".into(), ".jpeg".into()));
        assert_eq!(s("/a/Foto 1.JPG"), ("Foto 1".into(), ".JPG".into()));
        assert_eq!(s("/a/arquivo.tar.png"), ("arquivo.tar".into(), ".png".into()));
        assert_eq!(s("/a/sem-extensao"), ("sem-extensao".into(), "".into()));
        assert_eq!(s("/a/.oculto"), (".oculto".into(), "".into()));
        assert_eq!(s("/a/.oculto.png"), (".oculto".into(), ".png".into()));
    }

    #[test]
    fn validates_the_new_name() {
        let p = Path::new("/a/foto.jpeg");
        assert_eq!(target(p, "  férias 2024 ").unwrap(), Path::new("/a/férias 2024.jpeg"));
        assert_eq!(target(p, "   "), Err(RenameError::Empty));
        assert_eq!(target(p, "a/b"), Err(RenameError::Slash));
        assert_eq!(target(p, ".escondida"), Err(RenameError::LeadingDot));
        assert_eq!(target(p, "a\nb"), Err(RenameError::Control));
        assert_eq!(target(p, &"x".repeat(251)), Err(RenameError::TooLong));
        assert!(target(p, &"x".repeat(250 - 5)).is_ok()); // 250 + ".jpeg" = 255
        // Pontos no meio são parte do nome; a extensão continua a mesma.
        assert_eq!(target(p, "foto.png").unwrap(), Path::new("/a/foto.png.jpeg"));
    }

    #[test]
    fn renames_keeping_the_extension_and_content() {
        let dir = temp_dir("ok");
        let src = dir.join("IMG_0001.jpeg");
        std::fs::write(&src, b"conteudo").unwrap();
        let dest = rename_keep_extension(&src, "Praia").unwrap();
        assert_eq!(dest, dir.join("Praia.jpeg"));
        assert!(!src.exists());
        assert_eq!(std::fs::read(&dest).unwrap(), b"conteudo");
        // O mesmo nome não faz nada.
        assert_eq!(rename_keep_extension(&dest, "Praia").unwrap(), dest);
        // Só a capitalização.
        let dest2 = rename_keep_extension(&dest, "praia").unwrap();
        assert_eq!(dest2, dir.join("praia.jpeg"));
        assert!(dest2.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn never_replaces_another_file() {
        let dir = temp_dir("existe");
        let src = dir.join("a.png");
        let other = dir.join("b.png");
        std::fs::write(&src, b"A").unwrap();
        std::fs::write(&other, b"B").unwrap();
        assert_eq!(rename_keep_extension(&src, "b"), Err(RenameError::Exists("b.png".into())));
        assert_eq!(std::fs::read(&src).unwrap(), b"A");
        assert_eq!(std::fs::read(&other).unwrap(), b"B");
        // Um ficheiro com outra extensão não colide.
        std::fs::write(dir.join("c.jpg"), b"C").unwrap();
        assert_eq!(rename_keep_extension(&src, "c").unwrap(), dir.join("c.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_reports_the_error() {
        let dir = temp_dir("falta");
        let r = rename_keep_extension(&dir.join("nao-existe.png"), "outro");
        assert!(matches!(r, Err(RenameError::Failed(_))), "{r:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
