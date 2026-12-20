//! Arranca o Optic dentro do processo e executa ações para verificar a interface
//! sem rato nem ecrã (capturas, zoom, seleção, área de transferência, edição).
//!
//! Uso: cargo run --release --example harness -- <saida> <imagem> "<ação>;<ação>;..."
//! Ações: shot, canvas, resize:WxH, info, wait, ocr (espera pelas caixas),
//!        anim:segundos, dbl:i, tri:i, shift:i, drag:i:j, menu:i, clip,
//!        edit:<op> (v2: cw, ccw, fh, fv, s<graus>, crop<x>,<y>,<w>,<h>,
//!        ratio<w>x<h>, whole, result, reset), centre (ponto da imagem no centro),
//!        trace:<ação> (escala por frame durante uma animação), pan:dx:dy, roundtrip (erro máximo de widget_to_image ∘ image_to_widget),
//!        editor (abre o editor, v2 Fase 7), einfo, grab:<pega>:dx:dy (nw, n, ne, e, se, s, sw, w, move),
//!        grabanim:<pega>:segundos, slideanim:segundos, aspect:<rótulo>, portrait:0|1,
//!        nudge:dx:dy[:shift], straighten:graus (deslizador), actions:a,b,c (ativas e atalhos),
//!        export:clip|copy|replace (v2 Fase 8, sem diálogo), exported (espera), clipimg,
//!        clipnow (conteúdo posto pela janela, sem passar pelo compositor), ls:pasta,
//!        rename (abre o campo do nome), name:<texto>, enter, blur, clickout (clique fora do campo),
//!        rotate-cw / rotate-ccw (Ctrl+R / Ctrl+Shift+R), rotated (espera pela gravação),
//!        set:<chave>=<valor> (GSettings, ex.: set:ocr-layout=sparse), text (texto
//!        de todas as caixas), ou o nome de uma ação da janela (next, zoom-in,
//!        text-mode, copy, preferences, ...).
//! Requer OPTIC_PKGDATADIR com optic.gresource. Com OPTIC_SCHEMA_DIR (pasta com o
//! gschemas.compiled) a janela recebe um GSettings em memória (as Preferências
//! funcionam sem tocar no dconf do utilizador).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib, graphene};
use optic::window::OpticWindow;

fn render(widget: &impl IsA<gtk::Widget>, path: &std::path::Path) {
    let widget = widget.as_ref();
    let (w, h) = (widget.width(), widget.height());
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w as f64, h as f64);
    let Some(node) = snapshot.to_node() else { return };
    let renderer = widget.native().unwrap().renderer().unwrap();
    let texture = renderer.render_texture(&node, Some(&graphene::Rect::new(0.0, 0.0, w as f32, h as f32)));
    texture.save_to_png(path).unwrap();
    println!("shot {} {w}x{h}", path.display());
}

/// Média, p95, máximo e frames acima de 25 ms (intervalos entre frames, em ms).
fn frame_stats(d: &[f64]) -> String {
    let slow: Vec<usize> = d.iter().enumerate().filter(|(_, x)| **x > 25.0).map(|(i, _)| i).collect();
    let mut d = d.to_vec();
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = d.len().max(1);
    format!(
        "frames={} média={:.1}ms p95={:.1}ms máx={:.1}ms >25ms={}",
        d.len(), d.iter().sum::<f64>() / n as f64, d.get(n * 95 / 100).copied().unwrap_or(0.0),
        d.last().copied().unwrap_or(0.0), d.iter().filter(|x| **x > 25.0).count()
    ) + &format!(" (lentos nos frames {:?})", slow)
}

/// Ponto da pega no ecrã.
fn handle_point(win: &OpticWindow, name: &str) -> (f64, f64) {
    let r = win.crop_overlay().crop_rect().expect("sem recorte");
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (l, t, rr, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
    match name {
        "nw" => (l, t), "n" => (cx, t), "ne" => (rr, t), "e" => (rr, cy),
        "se" => (rr, b), "s" => (cx, b), "sw" => (l, b), "w" => (l, cy),
        "move" => (cx, cy),
        o => panic!("pega desconhecida: {o}"),
    }
}

fn edit_info(win: &OpticWindow) -> String {
    let panel = win.editor_panel();
    let e = win.canvas().edit();
    let r = win.crop_overlay().crop_rect();
    format!(
        "q={} fh={} fv={} s={:.1} aspect={:?} crop=({:.1},{:.1},{:.1},{:.1}) ecrã={} editing={} undo={} redo={}",
        e.quarter_turns, e.flip_h, e.flip_v, e.straighten_deg, e.aspect, e.crop.x, e.crop.y, e.crop.w, e.crop.h,
        r.map(|r| format!("({:.0},{:.0},{:.0},{:.0})", r.x, r.y, r.w, r.h)).unwrap_or_default(),
        win.is_editing(), panel.can_undo(), panel.can_redo()
    )
}

fn word_point(win: &OpticWindow, i: usize, fx: f32, fy: f32) -> (f64, f64) {
    let overlay = win.ocr_overlay();
    let layout = overlay.layout();
    let b = &layout.boxes[i];
    win.canvas().image_to_widget((b.x + b.w * fx) as f64, (b.y + b.h * fy) as f64)
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&args[1]);
    let image = PathBuf::from(&args[2]);
    let actions: Vec<String> = args[3].split(';').map(str::to_string).collect();
    std::fs::create_dir_all(&out).unwrap();
    std::env::set_var("OPTIC_DEBUG_TIMING", "1");

    let datadir = std::env::var("OPTIC_PKGDATADIR").expect("OPTIC_PKGDATADIR");
    gio::resources_register(&gio::Resource::load(PathBuf::from(datadir).join("optic.gresource")).unwrap());

    let app = adw::Application::builder()
        .application_id("io.github.mr0xff.OpticTest")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let t0 = glib::monotonic_time();
    let settings = std::env::var_os("OPTIC_SCHEMA_DIR").map(|dir| {
        let source = gio::SettingsSchemaSource::from_directory(dir, None, false).unwrap();
        let schema = source.lookup("io.github.mr0xff.Optic", false).unwrap();
        gio::Settings::new_full(&schema, Some(&gio::memory_settings_backend_new()), None)
    });
    app.connect_activate(move |app| {
        let win = OpticWindow::new(app, t0, settings.clone());
        let settings = settings.clone();
        win.open_file(&gio::File::for_path(&image));
        win.present();
        let actions = actions.clone();
        let out = out.clone();
        let index = Rc::new(Cell::new(0usize));
        let shots = Rc::new(Cell::new(0usize));
        let app = app.clone();
        glib::timeout_add_local_once(Duration::from_millis(1200), move || {
            glib::timeout_add_local(Duration::from_millis(400), move || {
                let i = index.get();
                if i >= actions.len() {
                    app.quit();
                    return glib::ControlFlow::Break;
                }
                let act = actions[i].as_str();
                let canvas = win.canvas();
                let overlay = win.ocr_overlay();
                // "rotated" repete-se até a foto rodada estar gravada.
                if act == "rotated" {
                    if win.is_rotating() {
                        return glib::ControlFlow::Continue;
                    }
                    let path = win.current_path().unwrap();
                    let (_, w, h) = gtk::gdk_pixbuf::Pixbuf::file_info(&path).unwrap();
                    println!("rotated ficheiro={w}x{h} orientação={} ecrã={:?}", optic::exif::read_orientation(&path), win.canvas().image_size());
                    index.set(i + 1);
                    return glib::ControlFlow::Continue;
                }
                // "exported" repete-se até a exportação acabar.
                if act == "exported" {
                    if win.is_exporting() {
                        return glib::ControlFlow::Continue;
                    }
                    println!("exported");
                    index.set(i + 1);
                    return glib::ControlFlow::Continue;
                }
                // "ocr" repete-se até haver caixas (máx. ~20 s).
                if act == "ocr" {
                    if overlay.n_boxes() == 0 && win.is_ocr_busy() {
                        return glib::ControlFlow::Continue;
                    }
                    println!("ocr boxes={}", overlay.n_boxes());
                    index.set(i + 1);
                    return glib::ControlFlow::Continue;
                }
                index.set(i + 1);
                let parts: Vec<&str> = act.split(':').collect();
                match parts[0] {
                    "shot" | "canvas" => {
                        let n = shots.get();
                        shots.set(n + 1);
                        let path = out.join(format!("{n:02}.png"));
                        if parts[0] == "shot" { render(&win, &path) } else { render(&canvas, &path) }
                    }
                    "resize" => {
                        let (w, h) = parts[1].split_once('x').unwrap();
                        win.set_default_size(w.parse().unwrap(), h.parse().unwrap());
                    }
                    "info" => {
                        let (title, sub) = win.header_text();
                        let (ox, oy) = canvas.offset();
                        println!(
                            "info scale={:.4} fit={} offset=({ox:.1},{oy:.1}) size={:?} widget={}x{} title={title} sub={sub}",
                            canvas.scale(), canvas.is_fit(), canvas.image_size(), canvas.width(), canvas.height()
                        );
                    }
                    "wait" => {}
                    "set" => {
                        let settings = settings.as_ref().expect("set: precisa de OPTIC_SCHEMA_DIR");
                        let (key, value) = parts[1].split_once('=').unwrap();
                        match value.parse::<f64>() {
                            Ok(v) => settings.set_double(key, v).unwrap(),
                            Err(_) => settings.set_string(key, value).unwrap(),
                        }
                        println!("set {key}={value}");
                    }
                    "text" => println!("text {:?}", overlay.all_text()),
                    "edit" => {
                        use optic::edit::{Aspect, EditState, Rect};
                        let op = parts[1];
                        let e = canvas.edit();
                        let mut whole = canvas.edit_whole();
                        let next = match op {
                            "cw" => e.rotate_cw(),
                            "ccw" => e.rotate_ccw(),
                            "fh" => e.flip_horizontal(),
                            "fv" => e.flip_vertical(),
                            "whole" => { whole = true; e }
                            "result" => { whole = false; e }
                            "reset" => EditState::new(e.width, e.height),
                            o if o.starts_with('s') => e.with_straighten(o[1..].parse().unwrap()),
                            o if o.starts_with("crop") => {
                                let v: Vec<f64> = o[4..].split(',').map(|x| x.parse().unwrap()).collect();
                                e.with_crop(Rect::new(v[0], v[1], v[2], v[3]))
                            }
                            o if o.starts_with("ratio") => {
                                let (w, h) = o[5..].split_once('x').unwrap();
                                e.with_aspect(Aspect::Ratio(w.parse().unwrap(), h.parse().unwrap()))
                            }
                            o => panic!("edição desconhecida: {o}"),
                        };
                        canvas.set_edit(next, whole);
                        let e = canvas.edit();
                        println!(
                            "edit {op}: q={} fh={} fv={} s={:.1} crop=({:.1},{:.1},{:.1},{:.1}) whole={whole}",
                            e.quarter_turns, e.flip_h, e.flip_v, e.straighten_deg, e.crop.x, e.crop.y, e.crop.w, e.crop.h
                        );
                    }
                    "pan" => canvas.pan_by(parts[1].parse().unwrap(), parts[2].parse().unwrap()),
                    "centre" => {
                        let (x, y) = canvas.widget_to_image(canvas.width() as f64 / 2.0, canvas.height() as f64 / 2.0);
                        println!("centre ({x:.1},{y:.1})");
                    }
                    "roundtrip" => {
                        let (w, h) = canvas.image_size();
                        let mut worst: f64 = 0.0;
                        for i in 0..=10 {
                            for j in 0..=10 {
                                let (x, y) = (w as f64 * i as f64 / 10.0, h as f64 * j as f64 / 10.0);
                                let (wx, wy) = canvas.image_to_widget(x, y);
                                let (bx, by) = canvas.widget_to_image(wx, wy);
                                worst = worst.max((bx - x).abs()).max((by - y).abs());
                            }
                        }
                        println!("roundtrip max_err={worst:.2e}");
                    }
                    "dbl" | "tri" | "shift" => {
                        let w: usize = parts[1].parse().unwrap();
                        let (x, y) = word_point(&win, w, 0.5, 0.5);
                        let (n, state) = match parts[0] {
                            "dbl" => (2, gdk::ModifierType::empty()),
                            "tri" => (3, gdk::ModifierType::empty()),
                            _ => (1, gdk::ModifierType::SHIFT_MASK),
                        };
                        overlay.on_pressed(state, n, x, y);
                        println!("sel {:?} {:?}", overlay.selection(), overlay.selected_text());
                    }
                    "drag" => {
                        let (a, b): (usize, usize) = (parts[1].parse().unwrap(), parts[2].parse().unwrap());
                        let start = word_point(&win, a, 0.1, 0.5);
                        let end = word_point(&win, b, 0.9, 0.5);
                        overlay.on_pressed(gdk::ModifierType::empty(), 1, start.0, start.1);
                        overlay.drag_selection(start, end.0 - start.0, end.1 - start.1);
                        overlay.end_drag();
                        println!("sel {:?} {:?}", overlay.selection(), overlay.selected_text());
                    }
                    "menu" => {
                        let (x, y) = word_point(&win, parts[1].parse().unwrap(), 0.5, 0.5);
                        overlay.show_menu(x, y);
                        println!("menu visible={}", overlay.is_menu_visible());
                    }
                    "clip" => {
                        win.clipboard().read_text_async(gio::Cancellable::NONE, |res| {
                            println!("clip {:?}", res.ok().flatten().map(|s| s.to_string()));
                        });
                    }
                    "anim" => {
                        let secs: f64 = parts[1].parse().unwrap();
                        let state: Rc<RefCell<(Option<i64>, i64, Vec<f64>)>> = Rc::new(RefCell::new((None, 0, Vec::new())));
                        canvas.add_tick_callback(move |c, clock| {
                            let t = clock.frame_time();
                            let mut st = state.borrow_mut();
                            let start = *st.0.get_or_insert(t);
                            if t != start {
                                let d = (t - st.1) as f64 / 1000.0;
                                st.2.push(d);
                            }
                            st.1 = t;
                            let phase = (t - start) as f64 / 1e6;
                            c.zoom_to_now(c.fit_scale() * (1.6 + 0.5 * (phase * 4.0).sin()), Some((400.0, 300.0)));
                            if (t - start) as f64 >= secs * 1e6 {
                                println!("anim {}", frame_stats(&st.2));
                                return glib::ControlFlow::Break;
                            }
                            glib::ControlFlow::Continue
                        });
                    }
                    "trace" => {
                        // Escala e deslocamento em cada frame durante 350 ms após a ação.
                        let samples: Rc<RefCell<(Option<i64>, Vec<String>, i32)>> = Rc::new(RefCell::new((None, Vec::new(), 0)));
                        let s2 = samples.clone();
                        canvas.add_tick_callback(move |c, clock| {
                            let t = clock.frame_time();
                            let mut st = s2.borrow_mut();
                            let start = *st.0.get_or_insert(t);
                            let (ox, oy) = c.offset();
                            let ms = (t - start) as f64 / 1000.0;
                            st.1.push(format!("{ms:.0}ms:{:.3}@({ox:.0},{oy:.0})", c.scale()));
                            if c.is_animating() { st.2 += 1; }
                            if ms >= 350.0 {
                                println!("trace {} frames_animados={} | {}", st.1.len(), st.2, st.1.join(" "));
                                return glib::ControlFlow::Break;
                            }
                            glib::ControlFlow::Continue
                        });
                        // "trace:zoom-in*3" ativa a ação 3 vezes seguidas (como degraus de roda).
                        let (action, times) = parts[1].split_once('*').map_or((parts[1], 1), |(a, n)| (a, n.parse().unwrap()));
                        for _ in 0..times {
                            let _ = WidgetExt::activate_action(&win, &format!("win.{action}"), None);
                        }
                    }
                    "einfo" => println!("einfo {}", edit_info(&win)),
                    // Nome do ficheiro: name:<texto> escreve no campo, enter confirma,
                    // blur tira-lhe o foco (clique na imagem).
                    "name" => {
                        let entry = win.name_entry();
                        entry.set_text(&act["name:".len()..]);
                        println!("name a_editar={} foco={} texto={:?}", win.is_renaming(), entry.has_focus() || entry.focus_child().is_some(), entry.text());
                    }
                    "enter" => {
                        win.name_entry().emit_activate();
                        let (title, sub) = win.header_text();
                        println!("enter a_editar={} title={title} sub={sub} erro={}", win.is_renaming(), win.name_entry().has_css_class("error"));
                    }
                    "bp" => {
                        let bp = win.current_breakpoint().and_then(|b| b.condition()).map(|c| c.to_str().to_string());
                        println!("bp largura={} header={} bp={bp:?}", win.width(), win.header_min_width());
                    }
                    "clickout" => {
                        win.rename_click_at(450.0, 300.0);
                        let (title, sub) = win.header_text();
                        println!("clickout a_editar={} title={title} sub={sub}", win.is_renaming());
                    }
                    "blur" => {
                        gtk::prelude::GtkWindowExt::set_focus(&win, None::<&gtk::Widget>);
                        let (title, sub) = win.header_text();
                        println!("blur a_editar={} title={title} sub={sub}", win.is_renaming());
                    }
                    "export" => {
                        use optic::window::ExportKind;
                        let kind = match parts[1] {
                            "clip" => ExportKind::Clipboard,
                            "copy" => ExportKind::SaveCopy,
                            "replace" => ExportKind::Replace,
                            o => panic!("exportação desconhecida: {o}"),
                        };
                        win.export_edit(kind);
                        println!("export {} a_exportar={}", parts[1], win.is_exporting());
                    }
                    "clipnow" => {
                        // O que a janela pôs na área de transferência, sem passar pelo
                        // compositor (em Wayland, sem foco, a escrita não chega lá).
                        let clip = win.clipboard();
                        match clip.content() {
                            Some(p) => {
                                let texture = p.value(gdk::Texture::static_type()).ok().and_then(|v| v.get::<gdk::Texture>().ok());
                                let text = p.value(String::static_type()).ok().and_then(|v| v.get::<String>().ok());
                                match (texture, text) {
                                    (Some(t), _) => println!("clipnow imagem {}x{}", t.width(), t.height()),
                                    (None, Some(t)) => println!("clipnow texto {:?}", t),
                                    _ => println!("clipnow formatos {}", p.formats().to_str()),
                                }
                            }
                            None => println!("clipnow vazio"),
                        }
                    }
                    "clipimg" => {
                        win.clipboard().read_texture_async(gio::Cancellable::NONE, |res| match res {
                            Ok(Some(t)) => println!("clipimg {}x{}", t.width(), t.height()),
                            other => println!("clipimg nada {:?}", other.err().map(|e| e.to_string())),
                        });
                    }
                    "ls" => {
                        let mut names: Vec<String> = std::fs::read_dir(parts[1]).unwrap()
                            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
                        names.sort();
                        println!("ls {}", names.join(" | "));
                    }
                    "actions" => {
                        // Estado das ações e respetivos atalhos.
                        let app = win.application().unwrap();
                        let line: Vec<String> = parts[1].split(',').map(|n| {
                            let enabled = ActionGroupExt::is_action_enabled(&win, n);
                            let text = win.action_state(n).and_then(|v| v.get::<bool>()).map(|b| format!("={b}")).unwrap_or_default();
                            let accels = app.accels_for_action(&format!("win.{n}"));
                            format!("{n}{text}:{}[{}]", if enabled { "on" } else { "off" }, accels.join(" "))
                        }).collect();
                        println!("actions {}", line.join(" "));
                    }
                    "editor" => {
                        let _ = WidgetExt::activate_action(&win, "win.edit", None);
                    }
                    "grab" => {
                        let (x, y) = handle_point(&win, parts[1]);
                        let (dx, dy): (f64, f64) = (parts[2].parse().unwrap(), parts[3].parse().unwrap());
                        let crop = win.crop_overlay();
                        let ok = crop.begin_drag(x, y);
                        for k in 1..=10 {
                            crop.drag_update(dx * k as f64 / 10.0, dy * k as f64 / 10.0);
                        }
                        crop.end_drag();
                        println!("grab {} ok={ok} {}", parts[1], edit_info(&win));
                    }
                    "aspect" => {
                        let label = &act["aspect:".len()..];
                        let ok = win.editor_panel().choose_aspect(label);
                        println!("aspect {label} ok={ok} {}", edit_info(&win));
                    }
                    "portrait" => {
                        win.editor_panel().set_portrait(parts[1] == "1");
                        println!("portrait {} {}", parts[1], edit_info(&win));
                    }
                    "nudge" => {
                        let (dx, dy): (f64, f64) = (parts[1].parse().unwrap(), parts[2].parse().unwrap());
                        win.editor_panel().nudge(dx, dy, parts.get(3) == Some(&"shift"));
                        println!("nudge {} {}", &act[6..], edit_info(&win));
                    }
                    "straighten" => {
                        let panel = win.editor_panel();
                        panel.begin_gesture();
                        panel.straighten_scale().set_value(parts[1].parse().unwrap());
                        panel.end_gesture();
                        println!("straighten {} {}", parts[1], edit_info(&win));
                    }
                    "grabanim" | "slideanim" => {
                        // Gesto contínuo durante `segundos`: mede os intervalos entre frames.
                        let slide = parts[0] == "slideanim";
                        let secs: f64 = parts[if slide { 1 } else { 2 }].parse().unwrap();
                        let panel = win.editor_panel();
                        let crop = win.crop_overlay();
                        if slide {
                            panel.begin_gesture();
                        } else {
                            let (x, y) = handle_point(&win, parts[1]);
                            assert!(crop.begin_drag(x, y));
                        }
                        let state: Rc<RefCell<(Option<i64>, i64, Vec<f64>)>> = Rc::new(RefCell::new((None, 0, Vec::new())));
                        let w2 = win.clone();
                        canvas.add_tick_callback(move |_, clock| {
                            let t = clock.frame_time();
                            let mut st = state.borrow_mut();
                            let start = *st.0.get_or_insert(t);
                            if t != start {
                                let d = (t - st.1) as f64 / 1000.0;
                                st.2.push(d);
                            }
                            st.1 = t;
                            let phase = (t - start) as f64 / 1e6;
                            let wave = (phase * 3.0).sin();
                            if slide {
                                panel.straighten_scale().set_value(30.0 * wave);
                            } else {
                                crop.drag_update(-120.0 * wave.abs(), -80.0 * wave.abs());
                            }
                            if phase >= secs {
                                if slide { panel.end_gesture() } else { crop.end_drag() }
                                println!("{} {} | {}", if slide { "slideanim" } else { "grabanim" }, frame_stats(&st.2), edit_info(&w2));
                                return glib::ControlFlow::Break;
                            }
                            glib::ControlFlow::Continue
                        });
                    }
                    name => {
                        let _ = WidgetExt::activate_action(&win, &format!("win.{name}"), None);
                    }
                }
                glib::ControlFlow::Continue
            });
        });
    });
    app.run_with_args(&[args[0].clone()])
}
