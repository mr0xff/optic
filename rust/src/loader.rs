//! Porta de src/loader.py: decodifica numa thread de trabalho (regras 1 e 6).
//!
//! Uma única thread atende dois lugares, o pedido da imagem atual e um
//! pré-carregamento; um pedido novo substitui o anterior do mesmo lugar e a
//! imagem atual tem prioridade. Os resultados chegam à thread principal por
//! um `async_channel`.

use std::collections::VecDeque;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use gtk::gdk;

use crate::exif::read_orientation;

#[derive(Clone)]
pub struct LoadResult {
    pub image_id: u64,
    pub path: PathBuf,
    pub texture: Option<gdk::Texture>,
    pub orientation: u8,
    pub error: Option<String>,
    pub decode_ms: f64,
}

/// Decodifica `path`. Corre fora da thread da UI.
pub fn decode(image_id: u64, path: &Path) -> LoadResult {
    let start = Instant::now();
    match gdk::Texture::from_filename(path) {
        Ok(texture) => LoadResult {
            image_id,
            path: path.to_path_buf(),
            texture: Some(texture),
            orientation: read_orientation(path),
            error: None,
            decode_ms: start.elapsed().as_secs_f64() * 1000.0,
        },
        Err(err) => LoadResult {
            image_id,
            path: path.to_path_buf(),
            texture: None,
            orientation: 1,
            error: Some(err.message().to_string()),
            decode_ms: 0.0,
        },
    }
}

type Key = (PathBuf, i64, i64);

fn file_key(path: &Path) -> Option<Key> {
    let meta = std::fs::metadata(path).ok()?;
    Some((path.to_path_buf(), meta.mtime(), meta.mtime_nsec()))
}

struct Request {
    image_id: u64,
    path: PathBuf,
    deliver: bool,
}

#[derive(Default)]
struct Slots {
    current: Option<Request>,
    preload: Option<Request>,
    cache: VecDeque<(Key, LoadResult)>,
}

struct Shared {
    slots: Mutex<Slots>,
    cond: Condvar,
    cache_size: usize,
    sender: async_channel::Sender<LoadResult>,
}

pub struct ImageLoader {
    shared: Arc<Shared>,
}

impl ImageLoader {
    /// Cria a thread de trabalho; os resultados de `load()` chegam pelo `Receiver`.
    pub fn new(cache_size: usize) -> (Self, async_channel::Receiver<LoadResult>) {
        let (sender, receiver) = async_channel::unbounded();
        let shared = Arc::new(Shared { slots: Mutex::default(), cond: Condvar::new(), cache_size, sender });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("optic-loader".into())
            .spawn(move || run(worker))
            .expect("não foi possível criar a thread do carregador");
        (Self { shared }, receiver)
    }

    /// Pede `path`; quem recebe compara `image_id` e descarta resultados obsoletos.
    pub fn load(&self, image_id: u64, path: &Path) {
        let mut slots = self.shared.slots.lock().unwrap();
        slots.current = Some(Request { image_id, path: path.to_path_buf(), deliver: true });
        self.shared.cond.notify_one();
    }

    /// Decodifica `path` em segundo plano para a próxima navegação ser imediata.
    pub fn preload(&self, path: &Path) {
        let mut slots = self.shared.slots.lock().unwrap();
        slots.preload = Some(Request { image_id: 0, path: path.to_path_buf(), deliver: false });
        self.shared.cond.notify_one();
    }
}

fn run(shared: Arc<Shared>) {
    loop {
        let request = {
            let mut slots = shared.slots.lock().unwrap();
            while slots.current.is_none() && slots.preload.is_none() {
                slots = shared.cond.wait(slots).unwrap();
            }
            slots.current.take().or_else(|| slots.preload.take()).unwrap()
        };
        let key = file_key(&request.path);
        let cached = key.as_ref().and_then(|k| {
            let mut slots = shared.slots.lock().unwrap();
            let pos = slots.cache.iter().position(|(ck, _)| ck == k)?;
            let entry = slots.cache.remove(pos).unwrap();
            let result = entry.1.clone();
            slots.cache.push_back(entry);
            Some(result)
        });
        let result = cached.unwrap_or_else(|| {
            let result = decode(request.image_id, &request.path);
            if let (Some(k), true) = (key, result.texture.is_some()) {
                let mut slots = shared.slots.lock().unwrap();
                slots.cache.push_back((k, result.clone()));
                while slots.cache.len() > shared.cache_size {
                    slots.cache.pop_front();
                }
            }
            result
        });
        if request.deliver {
            let result = LoadResult { image_id: request.image_id, ..result };
            if shared.sender.send_blocking(result).is_err() {
                return; // a janela fechou
            }
        }
    }
}
