//! Spike O1 do OneDrive (docs/onedrive.md): mede e verifica o que o GVfs dá
//! para ficheiros remotos, sem a interface do Optic.
//!
//! Uso: cargo run --release --example cloud_probe -- <modo> [argumentos]
//!
//! Só leitura:
//!   volumes                      volumes e montagens (contas do GNOME Online Accounts)
//!   mount <texto>                monta o volume cujo nome contém <texto>
//!   info <uri>                   query_info com os atributos do plano (duas vezes: fria e quente)
//!   list <uri> [-r] [-v]         lista a pasta (-r: árvore inteira; -v: uma linha por item)
//!   fetch <uri> <destino>        transfere com gio::File::copy e mede o tempo
//!   fuse <uri> <destino>         transfere pela montagem FUSE (std::fs::copy), para comparar
//!   preview <uri> <destino> [px] lê o preview::icon (miniatura do servidor) e grava-o
//!   monitor <uri> <segundos>     mostra os eventos do monitor de pasta
//!
//! Escrevem no destino (usar só numa pasta de teste):
//!   replace <uri> <ficheiro> <etag|atual|errado|->   replace_contents com o etag dado
//!   rename <uri> <nome>                               set_display_name
//!
//! <uri> aceita URIs (onedrive://…, dav://…, file://…) e caminhos locais.
//!
//! Lado Graph (tarefa 1.6), com o token da conta Microsoft das Contas online do
//! GNOME; o token nunca é impresso e chega ao curl pela entrada padrão.
//! <caminho> é relativo à raiz da unidade (o `OneDrive/` do GVfs):
//!   graph drive                              tipo de unidade (personal/business)
//!   graph item <caminho>                     id, eTag, cTag, tamanho, datas
//!   graph thumbs <caminho>                   miniaturas small/medium/large e tempos
//!   graph batch <pasta>                      miniaturas dos filhos num só $batch
//!   graph delta <pasta> <ficheiro-estado>    /delta; à segunda usa o deltaLink guardado
//! Com OPTIC_GRAPH_URL=http://localhost:8181/v1.0 e OPTIC_GRAPH_TOKEN=token-de-teste
//! fala com a Graph simulada de tests/cloud (docker compose) em vez da real.
//! Escrevem (só numa pasta de teste):
//!   graph mkdir <pai|/> <nome>               cria uma pasta (conflictBehavior=fail)
//!   graph put <caminho> <ficheiro> <atual|ctag|ctag:<valor>|errado|novo|->   PUT …/content com If-Match (eTag ou cTag)
//!   graph delete <caminho>                   apaga (vai para a reciclagem)

use std::error::Error;
use std::time::Instant;

use gtk::gio::prelude::*;
use gtk::{gdk_pixbuf, gio, glib};

type Res = Result<(), Box<dyn Error>>;

/// Atributos que o plano usa: nome interno e visível, etag, datas, miniatura.
const ATTRS: &str = "standard::name,standard::display-name,standard::type,standard::content-type,\
standard::fast-content-type,standard::size,etag::value,time::modified,time::created,preview::icon,\
access::can-rename,access::can-write,filesystem::remote";

const NO_CANCEL: Option<&gio::Cancellable> = None;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn file(arg: &str) -> gio::File {
    gio::File::for_commandline_arg(arg)
}

fn date(d: Option<glib::DateTime>) -> String {
    d.and_then(|d| d.format_iso8601().ok()).map(|s| s.to_string()).unwrap_or_else(|| "-".into())
}

/// `FileInfo::etag` avisa (g_critical) quando o atributo não veio; isto não.
fn etag_of(info: &gio::FileInfo) -> String {
    info.attribute_string("etag::value").map(|s| s.to_string()).unwrap_or_default()
}

fn arg<'a>(args: &'a [String], i: usize, what: &str) -> Result<&'a str, Box<dyn Error>> {
    args.get(i).map(String::as_str).ok_or_else(|| format!("falta {what}").into())
}

fn volumes() -> Res {
    let monitor = gio::VolumeMonitor::get();
    for v in monitor.volumes() {
        let ids: Vec<String> = v
            .enumerate_identifiers()
            .iter()
            .map(|k| format!("{k}={}", v.identifier(k).unwrap_or_default()))
            .collect();
        let mounted = v.get_mount().map(|m| m.root().uri().to_string()).unwrap_or_else(|| "-".into());
        let root = v.activation_root().map(|f| f.uri().to_string()).unwrap_or_else(|| "-".into());
        println!("volume  {}\n        ids: {}\n        raiz de ativação: {root}\n        montado em: {mounted}", v.name(), ids.join(" "));
    }
    for m in monitor.mounts() {
        let path = m.root().path().map(|p| p.display().to_string()).unwrap_or_else(|| "-".into());
        println!("mount   {} | {} | FUSE: {path}", m.name(), m.root().uri());
    }
    Ok(())
}

fn mount(text: &str) -> Res {
    let volume = gio::VolumeMonitor::get()
        .volumes()
        .into_iter()
        .find(|v| v.name().contains(text))
        .ok_or("nenhum volume com esse nome")?;
    if let Some(m) = volume.get_mount() {
        println!("já montado em {}", m.root().uri());
        return Ok(());
    }
    let main_loop = glib::MainLoop::new(None, false);
    let ml = main_loop.clone();
    let t = Instant::now();
    let v = volume.clone();
    volume.mount(gio::MountMountFlags::NONE, None::<&gio::MountOperation>, NO_CANCEL, move |r| {
        match r {
            Ok(()) => println!(
                "montado em {:.0} ms: {}",
                ms(t),
                v.get_mount().map(|m| m.root().uri().to_string()).unwrap_or_default()
            ),
            Err(e) => eprintln!("erro ao montar ({:.0} ms): {}", ms(t), e.message()),
        }
        ml.quit();
    });
    main_loop.run();
    Ok(())
}

fn print_info(info: &gio::FileInfo) {
    println!("  name:          {}", info.name().display());
    println!("  display-name:  {}", info.display_name());
    println!("  tipo:          {:?} / {}", info.file_type(), info.content_type().unwrap_or_default());
    println!("  tamanho:       {} bytes", info.size());
    println!("  etag:          {}", etag_of(info));
    println!("  modificado:    {}", date(info.modification_date_time()));
    let created = info
        .has_attribute("time::created")
        .then(|| glib::DateTime::from_unix_local(info.attribute_uint64("time::created") as i64).ok())
        .flatten();
    println!("  criado:        {}", date(created));
    let preview = info.attribute_object("preview::icon").map(|o| o.type_().name().to_string());
    println!("  preview::icon: {}", preview.unwrap_or_else(|| "-".into()));
    println!(
        "  pode renomear / escrever: {} / {}",
        info.boolean("access::can-rename"),
        info.boolean("access::can-write")
    );
}

fn info(uri: &str) -> Res {
    let f = file(uri);
    for pass in ["fria", "quente"] {
        let t = Instant::now();
        let info = f.query_info(ATTRS, gio::FileQueryInfoFlags::NONE, NO_CANCEL)?;
        println!("query_info ({pass}): {:.0} ms", ms(t));
        if pass == "fria" {
            print_info(&info);
        }
    }
    Ok(())
}

fn list(uri: &str, recursive: bool, verbose: bool) -> Res {
    let t = Instant::now();
    let mut first: Option<f64> = None;
    let (mut dirs, mut files, mut images, mut previews, mut folders_listed) = (0, 0, 0, 0, 0);
    let mut name_is_display = 0;
    let mut failed = 0;
    let mut queue = vec![file(uri)];
    while let Some(dir) = queue.pop() {
        let before = Instant::now();
        let entries = match dir.enumerate_children(ATTRS, gio::FileQueryInfoFlags::NONE, NO_CANCEL) {
            Ok(e) => e,
            // Na árvore, uma pasta ilegível (ex.: um item partilhado) não pára a medição.
            Err(e) if recursive && folders_listed > 0 => {
                eprintln!("  erro em {}: {}", dir.uri(), e.message());
                failed += 1;
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        folders_listed += 1;
        let mut count = 0;
        while let Some(info) = entries.next_file(NO_CANCEL)? {
            first.get_or_insert_with(|| ms(t));
            count += 1;
            if info.name().to_string_lossy() == info.display_name().as_str() {
                name_is_display += 1;
            }
            if info.file_type() == gio::FileType::Directory {
                dirs += 1;
                if recursive {
                    queue.push(entries.child(&info));
                }
            } else {
                files += 1;
                let ctype = info.content_type().or_else(|| info.attribute_string("standard::fast-content-type"));
                if ctype.is_some_and(|c| c.starts_with("image/")) {
                    images += 1;
                }
            }
            if info.attribute_object("preview::icon").is_some() {
                previews += 1;
            }
            if verbose {
                println!(
                    "{:?}\t{}\t{}\t{}\t{}\t{}",
                    info.file_type(),
                    info.name().display(),
                    info.display_name(),
                    etag_of(&info),
                    info.size(),
                    date(info.modification_date_time())
                );
            }
        }
        if recursive {
            eprintln!("  {:>6.0} ms  {count:>5} itens  {}", ms(before), dir.uri());
        }
    }
    println!(
        "{folders_listed} pasta(s) listada(s) em {:.0} ms (primeiro item aos {:.0} ms)",
        ms(t),
        first.unwrap_or(0.0)
    );
    println!("{dirs} pastas, {files} ficheiros, {images} imagens, {previews} com preview::icon; {failed} pasta(s) ilegível(eis)");
    println!("name == display-name em {name_is_display} de {} itens", dirs + files);
    Ok(())
}

fn fetch(uri: &str, dest: &str) -> Res {
    let (src, dst) = (file(uri), gio::File::for_path(dest));
    let t = Instant::now();
    let mut first: Option<f64> = None;
    let mut total = 0i64;
    let mut progress = |cur: i64, all: i64| {
        if cur > 0 {
            first.get_or_insert_with(|| ms(t));
        }
        total = all;
    };
    src.copy(&dst, gio::FileCopyFlags::OVERWRITE, NO_CANCEL, Some(&mut progress))?;
    let elapsed = ms(t);
    let size = std::fs::metadata(dest)?.len() as f64;
    println!(
        "{:.1} MB em {elapsed:.0} ms ({:.1} MB/s); primeiros bytes aos {:.0} ms; total anunciado {total}",
        size / 1e6,
        size / 1e6 / (elapsed / 1000.0),
        first.unwrap_or(0.0)
    );
    Ok(())
}

fn fuse(uri: &str, dest: &str) -> Res {
    let path = file(uri).path().ok_or("sem caminho FUSE (o gvfsd-fuse está a correr?)")?;
    println!("caminho FUSE: {}", path.display());
    let t = Instant::now();
    let size = std::fs::copy(&path, dest)? as f64;
    let elapsed = ms(t);
    println!("{:.1} MB em {elapsed:.0} ms ({:.1} MB/s)", size / 1e6, size / 1e6 / (elapsed / 1000.0));
    Ok(())
}

/// `LoadableIcon::load` do gio-rs trata o tipo devolvido como obrigatório, mas o
/// GVfsIcon do gvfsd-onedrive devolve NULL e o processo dá segmentation fault.
/// Chamar a função C com o tipo opcional evita-o.
fn load_icon(icon: &gio::LoadableIcon, size: i32) -> Result<(gio::InputStream, String), glib::Error> {
    use glib::translate::{from_glib_full, ToGlibPtr};
    unsafe {
        let mut ctype: *mut std::ffi::c_char = std::ptr::null_mut();
        let mut error = std::ptr::null_mut();
        let stream = gio::ffi::g_loadable_icon_load(icon.to_glib_none().0, size, &mut ctype, std::ptr::null_mut(), &mut error);
        if !error.is_null() {
            return Err(from_glib_full(error));
        }
        let ctype: Option<glib::GString> = from_glib_full(ctype);
        Ok((from_glib_full(stream), ctype.map(|s| s.to_string()).unwrap_or_else(|| "(tipo desconhecido)".into())))
    }
}

fn preview(uri: &str, dest: &str, size: i32) -> Res {
    let t = Instant::now();
    let info = file(uri).query_info("preview::icon", gio::FileQueryInfoFlags::NONE, NO_CANCEL)?;
    let object = info.attribute_object("preview::icon").ok_or("o item não tem preview::icon")?;
    println!("query_info: {:.0} ms; ícone: {}", ms(t), object.type_().name());
    if let Some(fi) = object.downcast_ref::<gio::FileIcon>() {
        println!("FileIcon aponta para {}", fi.file().uri());
    }
    let icon = object.downcast::<gio::LoadableIcon>().map_err(|_| "o preview::icon não é um LoadableIcon")?;
    let t = Instant::now();
    let (stream, ctype) = load_icon(&icon, size)?;
    // O stream do GVfsIcon não devolve fim de ficheiro (a leitura seguinte fica
    // presa): uma leitura curta marca o fim.
    const CHUNK: usize = 1024 * 1024;
    let mut bytes = Vec::new();
    loop {
        let chunk = stream.read_bytes(CHUNK, NO_CANCEL)?;
        bytes.extend_from_slice(&chunk);
        if chunk.len() < CHUNK {
            break;
        }
    }
    std::fs::write(dest, &bytes)?;
    let dims = gdk_pixbuf::Pixbuf::from_file(dest).map(|p| format!("{}x{}", p.width(), p.height()));
    println!(
        "miniatura: {} bytes, {ctype}, {} em {:.0} ms",
        bytes.len(),
        dims.unwrap_or_else(|e| format!("não decodificou: {}", e.message())),
        ms(t)
    );
    Ok(())
}

fn replace(uri: &str, local: &str, etag: &str) -> Res {
    let f = file(uri);
    let data = std::fs::read(local)?;
    let current = || -> Result<String, glib::Error> {
        Ok(etag_of(&f.query_info("etag::value", gio::FileQueryInfoFlags::NONE, NO_CANCEL)?))
    };
    let etag = match etag {
        "-" => None,
        "atual" => Some(current()?),
        "errado" => Some("optic-etag-que-nao-existe".to_string()),
        e => Some(e.to_string()),
    };
    println!("etag enviado: {}", etag.as_deref().unwrap_or("(nenhum)"));
    let t = Instant::now();
    match f.replace_contents(&data, etag.as_deref(), false, gio::FileCreateFlags::NONE, NO_CANCEL) {
        Ok(new) => println!("gravado em {:.0} ms; etag novo: {}", ms(t), new.unwrap_or_default()),
        Err(e) => println!(
            "recusado em {:.0} ms: {:?} — {}{}",
            ms(t),
            e.kind::<gio::IOErrorEnum>(),
            e.message(),
            if e.matches(gio::IOErrorEnum::WrongEtag) { " (WRONG_ETAG, como o plano espera)" } else { "" }
        ),
    }
    Ok(())
}

fn rename(uri: &str, name: &str) -> Res {
    let t = Instant::now();
    let renamed = file(uri).set_display_name(name, NO_CANCEL)?;
    println!("renomeado em {:.0} ms: {}", ms(t), renamed.uri());
    Ok(())
}

fn monitor(uri: &str, seconds: u32) -> Res {
    let m = file(uri).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, NO_CANCEL)?;
    println!("monitor: {} durante {seconds} s", m.type_().name());
    let t = Instant::now();
    m.connect_changed(move |_, f, other, event| {
        let other = other.map(|o| format!(" -> {}", o.uri())).unwrap_or_default();
        println!("{:>8.1} s  {event:?}  {}{other}", t.elapsed().as_secs_f64(), f.uri());
    });
    let main_loop = glib::MainLoop::new(None, false);
    let ml = main_loop.clone();
    glib::timeout_add_seconds_local_once(seconds, move || ml.quit());
    main_loop.run();
    drop(m);
    Ok(())
}

mod graph {
    //! Microsoft Graph com o token do GOA, para verificar o modelo híbrido.

    use super::{arg, ms, Res, NO_CANCEL};
    use gtk::{gio, glib};
    use serde_json::{json, Value};
    use std::error::Error;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    const GRAPH_REAL: &str = "https://graph.microsoft.com/v1.0";

    /// URL base da Graph: a real, ou a simulada de tests/cloud com `OPTIC_GRAPH_URL`.
    fn graph() -> String {
        std::env::var("OPTIC_GRAPH_URL").map(|u| u.trim_end_matches('/').to_string()).unwrap_or_else(|_| GRAPH_REAL.into())
    }
    const GOA: &str = "org.gnome.OnlineAccounts";

    pub struct Token {
        value: String,
        expires_in: i32,
    }

    fn call(conn: &gio::DBusConnection, path: &str, iface: &str, method: &str, reply: &str) -> Result<glib::Variant, Box<dyn Error>> {
        let ty = glib::VariantTy::new(reply)?;
        Ok(conn.call_sync(Some(GOA), path, iface, method, None, Some(ty), gio::DBusCallFlags::NONE, 30_000, NO_CANCEL)?)
    }

    /// Valor de `key` num dicionário `a{s*}`/`a{sv}` (o glib 0.21 não tem `lookup_value`).
    fn lookup(dict: &glib::Variant, key: &str) -> Option<glib::Variant> {
        (0..dict.n_children()).map(|j| dict.child_value(j)).find(|e| e.child_value(0).str() == Some(key)).map(|e| {
            let v = e.child_value(1);
            if v.is_type(glib::VariantTy::VARIANT) { v.as_variant().unwrap_or(v) } else { v }
        })
    }

    /// Conta `ms_graph` com o serviço Ficheiros ativo e a interface OAuth2.
    fn account(conn: &gio::DBusConnection) -> Result<String, Box<dyn Error>> {
        let objects = call(conn, "/org/gnome/OnlineAccounts", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", "(a{oa{sa{sv}}})")?.child_value(0);
        for i in 0..objects.n_children() {
            let entry = objects.child_value(i);
            let ifaces = entry.child_value(1);
            let Some(acc) = lookup(&ifaces, "org.gnome.OnlineAccounts.Account") else { continue };
            let provider = lookup(&acc, "ProviderType").and_then(|v| v.str().map(str::to_string));
            let files_off = lookup(&acc, "FilesDisabled").and_then(|v| v.get::<bool>()).unwrap_or(true);
            let oauth = lookup(&ifaces, "org.gnome.OnlineAccounts.OAuth2Based").is_some();
            if provider.as_deref() == Some("ms_graph") && !files_off && oauth {
                return Ok(entry.child_value(0).str().unwrap_or_default().to_string());
            }
        }
        Err("nenhuma conta Microsoft (ms_graph) com Ficheiros ativo nas Contas online".into())
    }

    pub fn token() -> Result<Token, Box<dyn Error>> {
        // token falso da Graph simulada: só com OPTIC_GRAPH_URL, para nunca o mandar à real
        if let Ok(value) = std::env::var("OPTIC_GRAPH_TOKEN") {
            if std::env::var("OPTIC_GRAPH_URL").is_err() {
                return Err("OPTIC_GRAPH_TOKEN só é aceite com OPTIC_GRAPH_URL (Graph simulada)".into());
            }
            return Ok(Token { value, expires_in: 0 });
        }
        let conn = gio::bus_get_sync(gio::BusType::Session, NO_CANCEL)?;
        let path = account(&conn)?;
        call(&conn, &path, "org.gnome.OnlineAccounts.Account", "EnsureCredentials", "(i)")?;
        let r = call(&conn, &path, "org.gnome.OnlineAccounts.OAuth2Based", "GetAccessToken", "(si)")?;
        Ok(Token { value: r.child_value(0).str().unwrap_or_default().to_string(), expires_in: r.child_value(1).get().unwrap_or(0) })
    }

    pub struct Reply {
        status: u32,
        total_ms: f64,
        first_byte_ms: f64,
        tls_ms: f64,
        body: Vec<u8>,
    }

    impl Reply {
        fn json(&self) -> Value {
            serde_json::from_slice(&self.body).unwrap_or(Value::Null)
        }
        fn ok(&self) -> bool {
            (200..300).contains(&self.status)
        }
        fn show(&self, what: &str) {
            let err = self.json();
            let detail = if self.ok() {
                String::new()
            } else {
                format!(" — {} {}", err["error"]["code"].as_str().unwrap_or(""), err["error"]["message"].as_str().unwrap_or(""))
            };
            println!("{what}: HTTP {} em {:.0} ms (ligação TLS pronta aos {:.0} ms, primeiro byte aos {:.0} ms){detail}", self.status, self.total_ms, self.tls_ms, self.first_byte_ms);
        }
    }

    fn quote(s: &str) -> String {
        s.replace('\\', "\\\\").replace('"', "\\\"")
    }

    /// Pedido HTTP pelo curl, com tudo (incluindo o token) na configuração lida
    /// da entrada padrão: nada sensível fica na linha de comando.
    fn request(token: Option<&Token>, method: &str, url: &str, headers: &[String], upload: Option<&str>, body: Option<&str>) -> Result<Reply, Box<dyn Error>> {
        let out = std::env::temp_dir().join(format!("cloud_probe-{}.body", std::process::id()));
        let mut cfg = format!(
            "url = \"{}\"\nrequest = \"{method}\"\nsilent\nshow-error\noutput = \"{}\"\nwrite-out = \"%{{http_code}} %{{time_total}} %{{time_starttransfer}} %{{time_appconnect}}\"\n",
            quote(url),
            quote(&out.display().to_string())
        );
        if let Some(t) = token {
            cfg += &format!("header = \"Authorization: Bearer {}\"\n", quote(&t.value));
        }
        for h in headers {
            cfg += &format!("header = \"{}\"\n", quote(h));
        }
        if let Some(f) = upload {
            cfg += &format!("upload-file = \"{}\"\n", quote(f));
        }
        if let Some(b) = body {
            cfg += &format!("data-binary = \"{}\"\n", quote(b));
        }
        let mut child = Command::new("curl").args(["-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        child.stdin.take().ok_or("sem stdin")?.write_all(cfg.as_bytes())?;
        let o = child.wait_with_output()?;
        let body = std::fs::read(&out).unwrap_or_default();
        let _ = std::fs::remove_file(&out);
        if !o.status.success() {
            return Err(format!("curl falhou: {}", String::from_utf8_lossy(&o.stderr).trim()).into());
        }
        let w = String::from_utf8_lossy(&o.stdout);
        let f: Vec<&str> = w.split_whitespace().collect();
        let num = |i: usize| f.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        Ok(Reply { status: num(0) as u32, total_ms: num(1) * 1000.0, first_byte_ms: num(2) * 1000.0, tls_ms: num(3) * 1000.0, body })
    }

    fn get(t: &Token, url: &str) -> Result<Reply, Box<dyn Error>> {
        request(Some(t), "GET", url, &[], None, None)
    }

    fn item_url(path: &str) -> String {
        let path = path.trim_matches('/');
        if path.is_empty() {
            format!("{}/me/drive/root", graph())
        } else {
            format!("{}/me/drive/root:/{}:", graph(), glib::Uri::escape_string(path, Some("/"), false))
        }
    }

    fn item(t: &Token, path: &str) -> Result<Value, Box<dyn Error>> {
        let r = get(t, &format!("{}?$select=id,name,eTag,cTag,size,createdDateTime,lastModifiedDateTime,file,folder", item_url(path)))?;
        r.show("item");
        if !r.ok() {
            return Err("item não encontrado".into());
        }
        Ok(r.json())
    }

    pub fn run(args: &[String]) -> Res {
        let sub = arg(args, 2, "o subcomando (drive, item, thumbs, batch, delta, mkdir, put, delete)")?;
        let t0 = Instant::now();
        let token = token()?;
        if std::env::var("OPTIC_GRAPH_URL").is_ok() {
            println!("Graph em {} (OPTIC_GRAPH_URL)", graph());
        }
        println!("token: {} caracteres, expira em {} s (obtido em {:.0} ms)", token.value.len(), token.expires_in, ms(t0));
        let t = &token;
        match sub {
            "drive" => {
                let r = get(t, &format!("{}/me/drive?$select=driveType", graph()))?;
                r.show("unidade");
                println!("driveType: {}", r.json()["driveType"]);
            }
            "item" => {
                let v = item(t, arg(args, 3, "o caminho")?)?;
                for k in ["name", "id", "eTag", "cTag", "size", "createdDateTime", "lastModifiedDateTime"] {
                    println!("  {k:<22} {}", v[k]);
                }
            }
            "mkdir" => {
                let parent = arg(args, 3, "a pasta-mãe")?;
                let name = arg(args, 4, "o nome")?;
                let body = json!({"name": name, "folder": {}, "@microsoft.graph.conflictBehavior": "fail"}).to_string();
                let url = format!("{}/children", item_url(parent));
                let r = request(Some(t), "POST", &url, &["Content-Type: application/json".into()], None, Some(&body))?;
                r.show("criar pasta");
            }
            "put" => {
                let path = arg(args, 3, "o caminho")?;
                let local = arg(args, 4, "o ficheiro local")?;
                let mode = arg(args, 5, "atual|ctag|ctag:<valor>|errado|novo|-")?;
                let mut headers = Vec::new();
                let mut url = format!("{}/content", item_url(path));
                match mode {
                    "atual" => {
                        let etag = item(t, path)?["eTag"].as_str().unwrap_or_default().to_string();
                        headers.push(format!("If-Match: {etag}"));
                    }
                    "ctag" => {
                        let ctag = item(t, path)?["cTag"].as_str().unwrap_or_default().to_string();
                        headers.push(format!("If-Match: {ctag}"));
                    }
                    old if old.starts_with("ctag:") => headers.push(format!("If-Match: {}", &old[5..])),
                    "errado" => headers.push("If-Match: \"{00000000-0000-0000-0000-000000000000},1\"".into()),
                    "novo" => url += "?@microsoft.graph.conflictBehavior=fail",
                    _ => {}
                }
                println!("cabeçalhos: {}", if headers.is_empty() { "(nenhum)".into() } else { headers.join("; ") });
                let r = request(Some(t), "PUT", &url, &headers, Some(local), None)?;
                r.show("envio");
                if r.ok() {
                    println!("eTag novo: {}", r.json()["eTag"]);
                }
            }
            "thumbs" => {
                let r = get(t, &format!("{}/thumbnails", item_url(arg(args, 3, "o caminho")?)))?;
                r.show("lista de miniaturas");
                let v = r.json();
                for size in ["small", "medium", "large"] {
                    let th = &v["value"][0][size];
                    let Some(url) = th["url"].as_str() else { continue };
                    let d = request(None, "GET", url, &[], None, None)?;
                    println!("  {size:<6} {}×{} px: {} bytes, HTTP {} em {:.0} ms", th["width"], th["height"], d.body.len(), d.status, d.total_ms);
                }
            }
            "batch" => {
                let folder = arg(args, 3, "a pasta")?;
                let r = get(t, &format!("{}/children?$select=id,name,file&$top=20", item_url(folder)))?;
                r.show("filhos");
                let ids: Vec<String> = r.json()["value"].as_array().into_iter().flatten().filter(|c| c["file"].is_object()).filter_map(|c| c["id"].as_str().map(String::from)).collect();
                let requests: Vec<Value> = ids.iter().enumerate().map(|(i, id)| json!({"id": (i + 1).to_string(), "method": "GET", "url": format!("/me/drive/items/{id}/thumbnails?select=medium")})).collect();
                let body = json!({ "requests": requests }).to_string();
                let r = request(Some(t), "POST", &format!("{}/$batch", graph()), &["Content-Type: application/json".into()], None, Some(&body))?;
                r.show(&format!("$batch de {} miniaturas", ids.len()));
                let ok = r.json()["responses"].as_array().map(|a| a.iter().filter(|x| x["status"] == 200).count()).unwrap_or(0);
                println!("respostas 200: {ok} de {}", ids.len());
            }
            "delta" => {
                let folder = arg(args, 3, "a pasta")?;
                let state = arg(args, 4, "o ficheiro de estado")?;
                let mut url = std::fs::read_to_string(state).ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| format!("{}/delta?$select=id,name,eTag,file,folder,deleted,parentReference", item_url(folder)));
                println!("{}", if url.contains("token=") { "a continuar a partir do deltaLink guardado" } else { "primeira volta" });
                let (mut pages, mut items, start) = (0, 0, Instant::now());
                loop {
                    let r = get(t, &url)?;
                    pages += 1;
                    if !r.ok() {
                        r.show("delta");
                        break;
                    }
                    let v = r.json();
                    for it in v["value"].as_array().into_iter().flatten() {
                        items += 1;
                        let kind = if it["deleted"].is_object() { "apagado" } else if it["folder"].is_object() { "pasta" } else { "ficheiro" };
                        println!("  {kind:<8} {} {}", it["name"], it["eTag"]);
                    }
                    if let Some(next) = v["@odata.nextLink"].as_str() {
                        url = next.to_string();
                    } else {
                        if let Some(link) = v["@odata.deltaLink"].as_str() {
                            std::fs::write(state, link)?;
                            println!("deltaLink guardado em {state}");
                        }
                        break;
                    }
                }
                println!("{items} itens em {pages} página(s), {:.0} ms", ms(start));
            }
            "delete" => {
                let r = request(Some(t), "DELETE", &item_url(arg(args, 3, "o caminho")?), &[], None, None)?;
                r.show("apagar");
            }
            other => return Err(format!("subcomando da Graph desconhecido: {other}").into()),
        }
        Ok(())
    }
}

fn run(args: &[String]) -> Res {
    let mode = arg(args, 1, "o modo")?;
    match mode {
        "volumes" => volumes(),
        "mount" => mount(arg(args, 2, "o texto do nome")?),
        "info" => info(arg(args, 2, "o URI")?),
        "list" => {
            let flags = &args[3.min(args.len())..];
            list(arg(args, 2, "o URI")?, flags.iter().any(|a| a == "-r"), flags.iter().any(|a| a == "-v"))
        }
        "fetch" => fetch(arg(args, 2, "o URI")?, arg(args, 3, "o destino")?),
        "fuse" => fuse(arg(args, 2, "o URI")?, arg(args, 3, "o destino")?),
        "preview" => {
            let px = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(512);
            preview(arg(args, 2, "o URI")?, arg(args, 3, "o destino")?, px)
        }
        "replace" => replace(arg(args, 2, "o URI")?, arg(args, 3, "o ficheiro local")?, arg(args, 4, "o etag")?),
        "rename" => rename(arg(args, 2, "o URI")?, arg(args, 3, "o nome novo")?),
        "monitor" => monitor(arg(args, 2, "o URI")?, arg(args, 3, "os segundos")?.parse()?),
        "graph" => graph::run(args),
        other => Err(format!("modo desconhecido: {other} (ver o comentário no início de cloud_probe.rs)").into()),
    }
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cloud_probe: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
