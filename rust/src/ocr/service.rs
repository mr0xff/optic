//! Serviço de OCR: motor numa thread de trabalho, com cache.
//!
//! - Só há um pedido pendente: um pedido novo substitui o anterior e
//!   interrompe o reconhecimento em curso, se for de outra imagem.
//! - Cache por (caminho, mtime, tamanho, opções do OCR), em memória e em
//!   `$XDG_CACHE_HOME/optic/ocr/` (JSON com `format`; mudar o formato invalida
//!   as entradas antigas).
//! - Os resultados chegam à thread principal por um `async_channel`.
//! - Largar o `OcrService` interrompe o OCR em curso e termina a thread (as
//!   opções mudaram: a janela cria um serviço novo).

use std::collections::VecDeque;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{create_engine, OcrEngine, OcrError, OcrOptions, OcrResult, TextBox};

pub const CACHE_FORMAT: u64 = 1;
const MEMORY_CACHE_SIZE: usize = 32;

/// sha256 de "formato\0caminho\0mtime_ns\0tamanho\0opções" (ver `OcrOptions::cache_id`).
pub fn cache_key(path: &Path, options: &OcrOptions) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let abs = abspath(path)?;
    let mtime_ns = meta.mtime() as i128 * 1_000_000_000 + meta.mtime_nsec() as i128;
    let raw = format!(
        "{CACHE_FORMAT}\0{}\0{mtime_ns}\0{}\0{}",
        abs.to_string_lossy(),
        meta.size(),
        options.cache_id()
    );
    Some(format!("{:x}", Sha256::digest(raw.as_bytes())))
}

/// Caminho absoluto e sem `.`/`..`, sem resolver links.
pub fn abspath(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let abs = std::path::absolute(path).ok()?;
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Some(out)
}

pub fn boxes_to_json(boxes: &[TextBox]) -> String {
    let rows: Vec<Value> = boxes
        .iter()
        .map(|b| {
            let quad: Vec<Value> = b.quad.iter().map(|(x, y)| json!([*x as f64, *y as f64])).collect();
            json!([b.text, b.x as f64, b.y as f64, b.w as f64, b.h as f64, quad, b.block, b.line, b.word, b.confidence as f64])
        })
        .collect();
    json!({"format": CACHE_FORMAT, "boxes": rows}).to_string()
}

pub fn boxes_from_json(text: &str) -> Option<Vec<TextBox>> {
    let data: Value = serde_json::from_str(text).ok()?;
    if data.get("format")?.as_u64()? != CACHE_FORMAT {
        return None;
    }
    let f = |v: &Value| v.as_f64().map(|n| n as f32);
    data.get("boxes")?
        .as_array()?
        .iter()
        .map(|row| {
            let r = row.as_array()?;
            let quad_v = r.get(5)?.as_array()?;
            if quad_v.len() != 4 {
                return None;
            }
            let mut quad = [(0.0, 0.0); 4];
            for (i, p) in quad_v.iter().enumerate() {
                let p = p.as_array()?;
                quad[i] = (f(p.first()?)?, f(p.get(1)?)?);
            }
            Some(TextBox {
                text: r.first()?.as_str()?.to_string(),
                x: f(r.get(1)?)?,
                y: f(r.get(2)?)?,
                w: f(r.get(3)?)?,
                h: f(r.get(4)?)?,
                quad,
                block: r.get(6)?.as_u64()? as u32,
                line: r.get(7)?.as_u64()? as u32,
                word: r.get(8)?.as_u64()? as u32,
                confidence: f(r.get(9)?)?,
            })
        })
        .collect()
}

pub fn default_cache_dir() -> PathBuf {
    gtk::glib::user_cache_dir().join("optic").join("ocr")
}

#[derive(Clone)]
struct Request {
    image_id: u64,
    path: PathBuf,
    key: Option<String>,
}

#[derive(Default)]
struct State {
    pending: Option<Request>,
    running: Option<Request>,
    memory: VecDeque<(String, Arc<Vec<TextBox>>)>,
    /// O serviço foi largado: a thread termina.
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
    cond: Condvar,
    engine: Mutex<Option<Arc<dyn OcrEngine>>>,
    engine_error: Mutex<Option<String>>,
    options: OcrOptions,
    cache_dir: PathBuf,
    sender: async_channel::Sender<OcrResult>,
}

pub struct OcrService {
    shared: Arc<Shared>,
}

impl OcrService {
    /// Cria o serviço e a sua thread; os resultados chegam pelo `Receiver`.
    pub fn new(options: OcrOptions, cache_dir: Option<PathBuf>) -> (Self, async_channel::Receiver<OcrResult>) {
        let (sender, receiver) = async_channel::unbounded();
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            cond: Condvar::new(),
            engine: Mutex::new(None),
            engine_error: Mutex::new(None),
            options,
            cache_dir: cache_dir.unwrap_or_else(default_cache_dir),
            sender,
        });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("optic-ocr".into())
            .spawn(move || run(worker))
            .expect("não foi possível criar a thread de OCR");
        (Self { shared }, receiver)
    }

    pub fn request(&self, image_id: u64, path: &Path) {
        let key = cache_key(path, &self.shared.options);
        let mut state = self.shared.state.lock().unwrap();
        if let Some(k) = &key {
            if let Some(pos) = state.memory.iter().position(|(mk, _)| mk == k) {
                let entry = state.memory.remove(pos).unwrap();
                let boxes = entry.1.clone();
                state.memory.push_back(entry);
                drop(state);
                let _ = self.shared.sender.send_blocking(OcrResult { image_id, boxes, error: None, elapsed_ms: 0.0, cached: true });
                return;
            }
        }
        state.pending = Some(Request { image_id, path: path.to_path_buf(), key });
        // Cancelar com o lock na mão: a thread de trabalho não pode passar ao
        // pedido novo (e ser ela a cancelada) enquanto não o largarmos.
        if state.running.as_ref().is_some_and(|r| r.path != path) {
            if let Some(engine) = self.shared.engine.lock().unwrap().as_ref() {
                engine.cancel();
            }
        }
        self.shared.cond.notify_one();
    }

    pub fn options(&self) -> &OcrOptions {
        &self.shared.options
    }

    /// Chave da cache para `path` com as opções deste serviço.
    pub fn key_for(&self, path: &Path) -> Option<String> {
        cache_key(path, &self.shared.options)
    }

    /// `path` é o ficheiro que tinha a chave `old_key`, com outro nome e o mesmo
    /// conteúdo: as caixas guardadas passam a valer também para o nome novo.
    pub fn renamed(&self, old_key: &str, path: &Path) {
        let Some(new_key) = self.key_for(path) else { return };
        let memory = {
            let state = self.shared.state.lock().unwrap();
            state.memory.iter().find(|(k, _)| k == old_key).map(|(_, b)| b.clone())
        };
        let Some(boxes) = memory.or_else(|| read_disk(&self.shared.cache_dir, old_key).map(Arc::new)) else { return };
        write_disk(&self.shared.cache_dir, &new_key, &boxes);
        remember(&self.shared, &new_key, boxes);
    }

    /// Esquece o pedido pendente e interrompe o que está a correr.
    pub fn cancel(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.pending = None;
        if state.running.is_some() {
            if let Some(engine) = self.shared.engine.lock().unwrap().as_ref() {
                engine.cancel();
            }
        }
    }
}

impl Drop for OcrService {
    fn drop(&mut self) {
        self.cancel();
        self.shared.state.lock().unwrap().closed = true;
        self.shared.cond.notify_one();
    }
}

fn run(shared: Arc<Shared>) {
    loop {
        let request = {
            let mut state = shared.state.lock().unwrap();
            while state.pending.is_none() && !state.closed {
                state = shared.cond.wait(state).unwrap();
            }
            if state.closed {
                return;
            }
            let request = state.pending.take().unwrap();
            state.running = Some(request.clone());
            request
        };
        let result = serve(&shared, &request);
        shared.state.lock().unwrap().running = None;
        if let Some(result) = result {
            if shared.sender.send_blocking(result).is_err() {
                return; // a janela fechou
            }
        }
    }
}

fn serve(shared: &Shared, request: &Request) -> Option<OcrResult> {
    let id = request.image_id;
    if let Some(key) = &request.key {
        if let Some(boxes) = read_disk(&shared.cache_dir, key) {
            let boxes = Arc::new(boxes);
            remember(shared, key, boxes.clone());
            return Some(OcrResult { image_id: id, boxes, error: None, elapsed_ms: 0.0, cached: true });
        }
    }
    let engine = match get_engine(shared) {
        Ok(e) => e,
        Err(msg) => return Some(OcrResult { image_id: id, boxes: Arc::default(), error: Some(msg), elapsed_ms: 0.0, cached: false }),
    };
    let start = Instant::now();
    match engine.recognize(&request.path) {
        Ok(boxes) => {
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            let boxes = Arc::new(boxes);
            if let Some(key) = &request.key {
                remember(shared, key, boxes.clone());
                write_disk(&shared.cache_dir, key, &boxes);
            }
            Some(OcrResult { image_id: id, boxes, error: None, elapsed_ms, cached: false })
        }
        Err(OcrError::Cancelled) => None,
        Err(OcrError::Failed(msg)) => Some(OcrResult { image_id: id, boxes: Arc::default(), error: Some(msg), elapsed_ms: 0.0, cached: false }),
    }
}

fn get_engine(shared: &Shared) -> Result<Arc<dyn OcrEngine>, String> {
    if let Some(err) = shared.engine_error.lock().unwrap().clone() {
        return Err(err);
    }
    let mut slot = shared.engine.lock().unwrap();
    if slot.is_none() {
        match create_engine(&shared.options) {
            Ok(engine) => *slot = Some(Arc::from(engine)),
            Err(e) => {
                *shared.engine_error.lock().unwrap() = Some(e.to_string());
                return Err(e.to_string());
            }
        }
    }
    Ok(slot.as_ref().unwrap().clone())
}

fn remember(shared: &Shared, key: &str, boxes: Arc<Vec<TextBox>>) {
    let mut state = shared.state.lock().unwrap();
    state.memory.retain(|(k, _)| k != key);
    state.memory.push_back((key.to_string(), boxes));
    while state.memory.len() > MEMORY_CACHE_SIZE {
        state.memory.pop_front();
    }
}

fn read_disk(dir: &Path, key: &str) -> Option<Vec<TextBox>> {
    boxes_from_json(&std::fs::read_to_string(dir.join(format!("{key}.json"))).ok()?)
}

fn write_disk(dir: &Path, key: &str, boxes: &[TextBox]) {
    // A cache em disco é opcional: erros são ignorados.
    let _ = std::fs::create_dir_all(dir);
    let target = dir.join(format!("{key}.json"));
    let tmp = dir.join(format!("{key}.tmp"));
    if std::fs::write(&tmp, boxes_to_json(boxes)).is_ok() {
        let _ = std::fs::rename(&tmp, &target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip() {
        let boxes = vec![TextBox {
            text: "Olá".into(),
            x: 1.5,
            y: 2.0,
            w: 3.0,
            h: 4.0,
            quad: [(1.5, 2.0), (4.5, 2.0), (4.5, 6.0), (1.5, 6.0)],
            block: 1,
            line: 0,
            word: 1,
            confidence: 0.9,
        }];
        assert_eq!(boxes_from_json(&boxes_to_json(&boxes)).unwrap(), boxes);
        assert!(boxes_from_json(r#"{"format": 999, "boxes": []}"#).is_none());
        assert!(boxes_from_json("lixo").is_none());
    }

    #[test]
    fn reads_cache_format_1() {
        let cached = r#"{"format": 1, "boxes": [["SAÍDA", 177.0, 256.0, 370.0, 99.0, [[177.0, 256.0], [547.0, 256.0], [547.0, 355.0], [177.0, 355.0]], 1, 0, 1, 0.96492615]]}"#;
        let boxes = boxes_from_json(cached).unwrap();
        assert_eq!(boxes[0].text, "SAÍDA");
        assert_eq!(boxes[0].quad[2], (547.0, 355.0));
    }

    #[test]
    fn cache_key_depends_on_file_and_settings() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/pagina-a4.png");
        let options = OcrOptions::default();
        let key = cache_key(&path, &options).unwrap();
        assert_eq!(key.len(), 64);
        assert_ne!(key, cache_key(&path, &OcrOptions::with_languages("eng")).unwrap());
        let sparse = OcrOptions { layout: super::super::options::Layout::Sparse, ..options.clone() };
        assert_ne!(key, cache_key(&path, &sparse).unwrap());
        assert!(cache_key(Path::new("/nao/existe.png"), &options).is_none());
        assert_eq!(abspath(Path::new("/a/b/../c/./d")).unwrap(), PathBuf::from("/a/c/d"));
    }
}
