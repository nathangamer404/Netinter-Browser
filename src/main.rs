#![windows_subsystem = "windows"]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::WindowBuilderExtWindows,
    window::{Fullscreen, Window, WindowBuilder},
};
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    Rect, WebView, WebViewBuilder,
};

const HOME_HTML: &str = include_str!("home.html");
const TOOLBAR_HTML: &str = include_str!("toolbar.html");
const POPUP_HTML: &str = include_str!("popup.html");
const TB_H: f64 = 84.0;
const SC_FILE: &str = "netinter_shortcuts.txt";

const EDGE_SHORTCUTS_JS: &str = r#"
document.addEventListener('keydown', function(e) {
  if (e.key === 'Escape') { window.ipc.postMessage('sc:close_popup'); }
  else if (e.ctrlKey && e.key.toLowerCase() === 't') { e.preventDefault(); window.ipc.postMessage('sc:new_tab'); }
  else if (e.ctrlKey && e.key.toLowerCase() === 'w') { e.preventDefault(); window.ipc.postMessage('sc:close_tab'); }
  else if (e.ctrlKey && e.key.toLowerCase() === 'l') { e.preventDefault(); window.ipc.postMessage('sc:focus_url'); }
  else if (e.ctrlKey && e.key.toLowerCase() === 'j') { e.preventDefault(); window.ipc.postMessage('sc:downloads'); }
  else if (e.ctrlKey && e.key.toLowerCase() === 'r') { e.preventDefault(); location.reload(); }
  else if (e.ctrlKey && (e.key === '+' || e.key === '=')) { e.preventDefault(); window.ipc.postMessage('sc:zoom_in'); }
  else if (e.ctrlKey && e.key === '-') { e.preventDefault(); window.ipc.postMessage('sc:zoom_out'); }
  else if (e.ctrlKey && e.key === '0') { e.preventDefault(); window.ipc.postMessage('sc:zoom_reset'); }
  else if (e.key === 'F5') { e.preventDefault(); location.reload(); }
  else if (e.key === 'F11') { e.preventDefault(); window.ipc.postMessage('sc:fullscreen'); }
  else if (e.key === 'F12') { e.preventDefault(); window.ipc.postMessage('sc:devtools'); }
  else if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); history.back(); }
  else if (e.altKey && e.key === 'ArrowRight') { e.preventDefault(); history.forward(); }
  else if (e.altKey && e.key === 'Home') { e.preventDefault(); window.ipc.postMessage('sc:home'); }
});
document.addEventListener('mousedown', function() { window.ipc.postMessage('sc:close_popup'); });
"#;

#[derive(Debug)]
enum UserEvent {
    SwitchTab(usize),
    CloseTab(usize),
    Navigate(String),
    GoBack,
    GoForward,
    Reload,
    GoHome,
    ZoomDelta(f64),
    ZoomReset,
    DevTools,
    Fullscreen,
    TogglePopup(String),
    ClosePopup,
    Minimize,
    Maximize,
    Close,
    Drag,
    ReqShortcuts(usize),
    AddShortcut(String, String),
    DelShortcut(usize),
    TitleChanged(usize, String),
    UrlChanged(usize, String),
    DownloadStarted(String, String),
    DownloadFinished(String, bool),
    OpenDlFolder,
    OpenFile(String),
    ToolbarShortcut(String),
}
fn downloads_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(|u| PathBuf::from(u).join("Downloads"))
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn load_shortcuts() -> Vec<(String, String)> {
    fs::read_to_string(SC_FILE)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (n, u) = l.split_once('|')?;
            (!n.trim().is_empty() && !u.trim().is_empty())
                .then(|| (n.trim().to_string(), u.trim().to_string()))
        })
        .collect()
}

fn save_shortcuts(list: &[(String, String)]) {
    let out: Vec<String> = list
        .iter()
        .map(|(n, u)| format!("{}|{}", n.replace('|', " "), u.replace('|', "")))
        .collect();
    let _ = fs::write(SC_FILE, out.join("\n"));
}

fn shortcuts_js() -> String {
    let items: Vec<String> = load_shortcuts()
        .into_iter()
        .map(|(n, u)| {
            let en = n.replace('\\', "\\\\").replace('"', "\\\"");
            let eu = u.replace('\\', "\\\\").replace('"', "\\\"");
            format!(r#"{{"name":"{}","url":"{}"}}"#, en, eu)
        })
        .collect();
    format!("if(window.renderShortcuts) window.renderShortcuts([{}]);", items.join(","))
}

fn create_tab(win: &Window, id: usize, proxy: EventLoopProxy<UserEvent>) -> wry::Result<WebView> {
    let s = win.inner_size().to_logical::<f64>(win.scale_factor());
    let p_ipc = proxy.clone();
    let p_title = proxy.clone();
    let p_url = proxy.clone();
    let p_dl_start = proxy.clone();
    let p_dl_end = proxy;

    WebViewBuilder::new()
        .with_html(HOME_HTML)
        .with_initialization_script(EDGE_SHORTCUTS_JS)
        .with_bounds(Rect {
            position: LogicalPosition::new(0.0, TB_H).into(),
            size: LogicalSize::new(s.width, (s.height - TB_H).max(0.0)).into(),
        })
        .with_devtools(true)
        .with_document_title_changed_handler(move |title| {
            let _ = p_title.send_event(UserEvent::TitleChanged(id, title));
        })
        .with_on_page_load_handler(move |_, url| {
            let _ = p_url.send_event(UserEvent::UrlChanged(id, url));
        })
        .with_download_started_handler(move |_, default_path| {
            let file_name = default_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("arquivo_baixado")
                .to_string();
            let final_path = downloads_dir().join(&file_name);
            *default_path = final_path.clone();
            let _ = p_dl_start.send_event(UserEvent::DownloadStarted(
                file_name,
                final_path.to_string_lossy().to_string(),
            ));
            true
        })
        .with_download_completed_handler(move |_, path, success| {
            let p_str = path
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let _ = p_dl_end.send_event(UserEvent::DownloadFinished(p_str, success));
        })
        .with_ipc_handler(move |req| {
            let m = req.body();
            if m == "req_shortcuts" {
                let _ = p_ipc.send_event(UserEvent::ReqShortcuts(id));
            } else if let Some(rest) = m.strip_prefix("add_shortcut:") {
                if let Some((n, u)) = rest.split_once('|') {
                    let _ = p_ipc.send_event(UserEvent::AddShortcut(n.into(), u.into()));
                }
            } else if let Some(i) = m.strip_prefix("del_shortcut:") {
                if let Ok(idx) = i.parse() {
                    let _ = p_ipc.send_event(UserEvent::DelShortcut(idx));
                }
            } else if let Some(sc) = m.strip_prefix("sc:") {
                match sc {
                    "close_popup" => { let _ = p_ipc.send_event(UserEvent::ClosePopup); }
                    "fullscreen" => { let _ = p_ipc.send_event(UserEvent::Fullscreen); }
                    "devtools" => { let _ = p_ipc.send_event(UserEvent::DevTools); }
                    "home" => { let _ = p_ipc.send_event(UserEvent::GoHome); }
                    "zoom_in" => { let _ = p_ipc.send_event(UserEvent::ZoomDelta(0.1)); }
                    "zoom_out" => { let _ = p_ipc.send_event(UserEvent::ZoomDelta(-0.1)); }
                    "zoom_reset" => { let _ = p_ipc.send_event(UserEvent::ZoomReset); }
                    other => { let _ = p_ipc.send_event(UserEvent::ToolbarShortcut(other.into())); }
                }
            }
        })
        .build_as_child(win)
}
fn main() -> wry::Result<()> {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Netinter Browser")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .build(&event_loop)
        .unwrap();

    let ws = window.inner_size().to_logical::<f64>(window.scale_factor());

    let p_tb = proxy.clone();
    let toolbar = WebViewBuilder::new()
        .with_html(TOOLBAR_HTML)
        .with_bounds(Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(ws.width, TB_H).into(),
        })
        .with_focused(true)
        .with_ipc_handler(move |req| {
            let m = req.body();
            let ev = if let Some(u) = m.strip_prefix("nav:") { Some(UserEvent::Navigate(u.into())) }
            else if let Some(i) = m.strip_prefix("new_tab:") { i.parse().ok().map(UserEvent::SwitchTab) }
            else if let Some(i) = m.strip_prefix("switch_tab:") { i.parse().ok().map(UserEvent::SwitchTab) }
            else if let Some(i) = m.strip_prefix("close_tab:") { i.parse().ok().map(UserEvent::CloseTab) }
            else if let Some(p) = m.strip_prefix("toggle_pop:") { Some(UserEvent::TogglePopup(p.into())) }
            else {
                match m.as_str() {
                    "back" => Some(UserEvent::GoBack),
                    "forward" => Some(UserEvent::GoForward),
                    "reload" => Some(UserEvent::Reload),
                    "home" => Some(UserEvent::GoHome),
                    "devtools" => Some(UserEvent::DevTools),
                    "fullscreen" => Some(UserEvent::Fullscreen),
                    "minimize" => Some(UserEvent::Minimize),
                    "maximize" => Some(UserEvent::Maximize),
                    "close" => Some(UserEvent::Close),
                    "drag" => Some(UserEvent::Drag),
                    _ => None,
                }
            };
            if let Some(e) = ev { let _ = p_tb.send_event(e); }
        })
        .build_as_child(&window)?;

    let mut tabs: HashMap<usize, WebView> = HashMap::new();
    tabs.insert(1, create_tab(&window, 1, proxy.clone())?);
    let mut active_id: usize = 1;
    let mut current_zoom: f64 = 1.0;

    let popup_win = WindowBuilder::new()
        .with_decorations(false)
        .with_visible(false)
        .with_always_on_top(true)
        .with_skip_taskbar(true)
        .with_inner_size(LogicalSize::new(295.0, 265.0))
        .build(&event_loop)
        .unwrap();

    let p_pop = proxy.clone();
    let popup_wv = WebViewBuilder::new()
        .with_html(POPUP_HTML)
        .with_bounds(Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(295.0, 265.0).into(),
        })
        .with_ipc_handler(move |req| {
            let m = req.body();
            let ev = if let Some(u) = m.strip_prefix("nav:") { Some(UserEvent::Navigate(u.into())) }
            else if let Some(f) = m.strip_prefix("open_file:") { Some(UserEvent::OpenFile(f.into())) }
            else {
                match m.as_str() {
                    "open_dl_folder" => Some(UserEvent::OpenDlFolder),
                    "zoom_in" => Some(UserEvent::ZoomDelta(0.1)),
                    "zoom_out" => Some(UserEvent::ZoomDelta(-0.1)),
                    "zoom_reset" => Some(UserEvent::ZoomReset),
                    "fullscreen" => Some(UserEvent::Fullscreen),
                    "devtools" => Some(UserEvent::DevTools),
                    "close_popup" => Some(UserEvent::ClosePopup),
                    _ => None,
                }
            };
            if let Some(e) = ev {
                let _ = p_pop.send_event(UserEvent::ClosePopup);
                let _ = p_pop.send_event(e);
            }
        })
        .build_as_child(&popup_win)?;
                let mut open_pop_mode: Option<String> = None;
    let mut dl_history: Vec<(String, String, bool)> = Vec::new();

    let sync_popup = |pop_w: &Window, pop_v: &WebView, main_w: &Window, mode: &str, dls: &mut Vec<(String, String, bool)>| {
        for item in dls.iter_mut() {
            if !item.2 {
                if let Ok(meta) = fs::metadata(&item.1) {
                    if meta.len() > 0 { item.2 = true; }
                }
            }
        }
        let pw = 295.0;
        let ph = 250.0;
        if let Ok(pos) = main_w.outer_position() {
            let sf = main_w.scale_factor();
            let lpos = pos.to_logical::<f64>(sf);
            let lsize = main_w.inner_size().to_logical::<f64>(sf);
            pop_w.set_inner_size(LogicalSize::new(pw, ph));
            pop_w.set_outer_position(LogicalPosition::new(lpos.x + lsize.width - pw - 12.0, lpos.y + 84.0));
        }
        let real_size = pop_w.inner_size();
        let _ = pop_v.set_bounds(Rect {
            position: wry::dpi::PhysicalPosition::new(0, 0).into(),
            size: wry::dpi::PhysicalSize::new(real_size.width, real_size.height).into(),
        });
        let items: Vec<String> = dls.iter().map(|(n, p, done)| {
            let en = n.replace('\\', "\\\\").replace('"', "\\\"");
            let ep = p.replace('\\', "\\\\").replace('"', "\\\"");
            format!(r#"{{"name":"{}","path":"{}","done":{}}}"#, en, ep, done)
        }).collect();
        let _ = pop_v.evaluate_script(&format!("if(window.setMode) window.setMode(\"{}\", [{}]);", mode, items.join(",")));
        pop_w.set_visible(true);
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { window_id, event: WindowEvent::CloseRequested, .. } if window_id == window.id() => {
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { window_id, event: WindowEvent::Resized(_), .. } if window_id == window.id() => {
                open_pop_mode = None;
                popup_win.set_visible(false);
                let s = window.inner_size().to_logical::<f64>(window.scale_factor());
                let _ = toolbar.set_bounds(Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(s.width, TB_H).into() });
                let b = Rect { position: LogicalPosition::new(0.0, TB_H).into(), size: LogicalSize::new(s.width, (s.height - TB_H).max(0.0)).into() };
                for wv in tabs.values() { let _ = wv.set_bounds(b); }
            }
            Event::UserEvent(ev) => match ev {
                UserEvent::SwitchTab(id) => {
                    open_pop_mode = None;
                    popup_win.set_visible(false);
                    if !tabs.contains_key(&id) {
                        if let Ok(wv) = create_tab(&window, id, proxy.clone()) { tabs.insert(id, wv); }
                    }
                    for (tid, wv) in &tabs { let _ = wv.set_visible(*tid == id); }
                    active_id = id;
                }
                UserEvent::CloseTab(id) => { tabs.remove(&id); }
                UserEvent::Navigate(u) => {
                    open_pop_mode = None;
                    popup_win.set_visible(false);
                    if u.starts_with("http") {
                        let esc = u.replace('\\', "\\\\").replace('"', "\\\"");
                        let _ = toolbar.evaluate_script(&format!("if(window.onNavUrl) window.onNavUrl(\"{}\");", esc));
                    }
                    if let Some(wv) = tabs.get(&active_id) { let _ = wv.load_url(&u); }
                }
                UserEvent::GoHome => {
                    open_pop_mode = None;
                    popup_win.set_visible(false);
                    if let Some(wv) = tabs.get(&active_id) {
                        let _ = wv.load_html(HOME_HTML);
                        let _ = toolbar.evaluate_script("window.onHomeTrigger()");
                    }
                }
                UserEvent::TitleChanged(tid, title) => {
                    let esc = title.replace('\\', "\\\\").replace('"', "\\\"");
                    let _ = toolbar.evaluate_script(&format!("if(window.setTabTitle) window.setTabTitle({}, \"{}\");", tid, esc));
                }
                UserEvent::UrlChanged(tid, url) => {
                    let esc = url.replace('\\', "\\\\").replace('"', "\\\"");
                    let _ = toolbar.evaluate_script(&format!("if(window.setTabUrl) window.setTabUrl({}, \"{}\");", tid, esc));
                }
                UserEvent::DownloadStarted(name, path) => {
                    dl_history.push((name, path, false));
                    let _ = toolbar.evaluate_script("if(window.onDownloadNotify) window.onDownloadNotify();");
                    open_pop_mode = Some("downloads".into());
                    sync_popup(&popup_win, &popup_wv, &window, "downloads", &mut dl_history);
                }
                UserEvent::DownloadFinished(path, _) => {
                    if let Some(item) = dl_history.iter_mut().rev().find(|x| !x.2) {
                        if !path.is_empty() { item.1 = path; }
                        item.2 = true;
                    }
                    if open_pop_mode.as_deref() == Some("downloads") {
                        sync_popup(&popup_win, &popup_wv, &window, "downloads", &mut dl_history);
                    }
                }
                UserEvent::TogglePopup(mode) => {
                    if open_pop_mode.as_deref() == Some(mode.as_str()) {
                        open_pop_mode = None;
                        popup_win.set_visible(false);
                    } else {
                        open_pop_mode = Some(mode.clone());
                        sync_popup(&popup_win, &popup_wv, &window, &mode, &mut dl_history);
                    }
                }
                UserEvent::ClosePopup => { open_pop_mode = None; popup_win.set_visible(false); }
                UserEvent::OpenDlFolder => { let _ = Command::new("explorer").arg(downloads_dir()).spawn(); }
                UserEvent::OpenFile(p) => { let _ = Command::new("cmd").args(["/C", "start", "", &p]).spawn(); }
                UserEvent::ToolbarShortcut(sc) => {
                    let _ = toolbar.evaluate_script(&format!("if(window.onShortcut) window.onShortcut(\"{}\");", sc));
                }
                UserEvent::ReqShortcuts(tid) => { if let Some(wv) = tabs.get(&tid) { let _ = wv.evaluate_script(&shortcuts_js()); } }
                UserEvent::AddShortcut(n, u) => {
                    let mut list = load_shortcuts();
                    list.push((n, u));
                    save_shortcuts(&list);
                    let js = shortcuts_js();
                    for wv in tabs.values() { let _ = wv.evaluate_script(&js); }
                }
                UserEvent::DelShortcut(idx) => {
                    let mut list = load_shortcuts();
                    if idx < list.len() { list.remove(idx); save_shortcuts(&list); }
                    let js = shortcuts_js();
                    for wv in tabs.values() { let _ = wv.evaluate_script(&js); }
                }
                UserEvent::GoBack => { if let Some(wv) = tabs.get(&active_id) { let _ = wv.evaluate_script("history.back()"); } }
                UserEvent::GoForward => { if let Some(wv) = tabs.get(&active_id) { let _ = wv.evaluate_script("history.forward()"); } }
                UserEvent::Reload => { if let Some(wv) = tabs.get(&active_id) { let _ = wv.evaluate_script("location.reload()"); } }
                UserEvent::ZoomDelta(d) => {
                    current_zoom = (current_zoom + d).clamp(0.5, 2.5);
                    if let Some(wv) = tabs.get(&active_id) { let _ = wv.zoom(current_zoom); }
                }
                UserEvent::ZoomReset => {
                    current_zoom = 1.0;
                    if let Some(wv) = tabs.get(&active_id) { let _ = wv.zoom(1.0); }
                }
                UserEvent::DevTools => { if let Some(wv) = tabs.get(&active_id) { wv.open_devtools(); } }
                UserEvent::Fullscreen => {
                    let fs = window.fullscreen().is_some();
                    window.set_fullscreen(if fs { None } else { Some(Fullscreen::Borderless(None)) });
                }
                UserEvent::Minimize => { open_pop_mode = None; popup_win.set_visible(false); window.set_minimized(true); }
                UserEvent::Maximize => { open_pop_mode = None; popup_win.set_visible(false); window.set_maximized(!window.is_maximized()); }
                UserEvent::Close => *control_flow = ControlFlow::Exit,
                UserEvent::Drag => { open_pop_mode = None; popup_win.set_visible(false); let _ = window.drag_window(); }
            },
            _ => (),
        }
    });
}
