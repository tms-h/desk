//! desk-rs: a Bloomberg-style terminal. One UI thread renders; input and data arrive over a channel.
mod app;
mod alerts;
mod analytics;
mod app_expr;
mod app_live;
mod app_lp;
mod chart;
mod demo;
mod eco;
mod explain;
mod expr;
mod finance;
mod fund;
mod holdings;
mod live;
mod market;
mod lp;
mod mouse;
mod model;
mod offhours;
mod options;
mod record;
mod research;
mod resolve;
mod rvdata;
mod rvmath;
mod pnl;
mod moomoo;
mod ui_pnl;
mod store;
mod ui_alrt;
mod ui_fund;
mod ui_lp;
mod ui_opt;
mod ui_rv;
mod theme;
mod ui;
mod ui_mkt;
mod app_mkt;

use crossterm::event::{self, Event, KeyEventKind};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub enum Msg {
    Input(Event),
    Data(live::Resp),
}

struct Perf {
    file: Option<std::fs::File>,
}
impl Perf {
    fn log(&mut self, line: String) {
        if let Some(f) = &mut self.file {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Set once ratatui owns the terminal; the panic hook only restores it then.
static TUI_ON: AtomicBool = AtomicBool::new(false);

/// CLI modes (--get, --probe) die quietly on a closed pipe (`| head`) like other Unix tools,
/// instead of Rust's ignored SIGPIPE turning every println! into a panic.
fn default_sigpipe() {
    unsafe extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }
    const SIGPIPE: i32 = 13;
    const SIG_DFL: usize = 0;
    unsafe { signal(SIGPIPE, SIG_DFL) };
}

/// Panics go to a log file, never over the screen; a main-thread panic restores the terminal first.
/// Nothing in the hook may panic: a panic inside the hook aborts the process.
fn install_panic_hook() {
    let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/desk");
    let _ = std::fs::create_dir_all(&dir);
    let log = dir.join("desk-rs.log");
    let main_id = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let line = format!("{} panic in {:?}: {info}\n", chrono::Local::now().format("%F %T"), thread.name());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
            let _ = f.write_all(line.as_bytes());
        }
        if thread.id() == main_id {
            if TUI_ON.load(Ordering::Relaxed) {
                mouse_capture(false);
                // try_restore, not restore: restore() eprintln!s on failure, which panics if stderr is gone too
                let _ = ratatui::try_restore();
            }
            let _ = writeln!(std::io::stderr(), "{line}");
        }
    }));
}

/// Clicks and wheel only (1000 + SGR 1006): no motion reports, so a moving pointer costs nothing.
/// Kitty and most terminals select text with shift+drag while an app has the mouse.
fn mouse_capture(on: bool) {
    let mut out = std::io::stdout();
    let _ = out.write_all(if on { b"\x1b[?1000h\x1b[?1006h" } else { b"\x1b[?1006l\x1b[?1000l" });
    let _ = out.flush();
}

fn main() -> anyhow::Result<()> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let demo_mode = args.iter().any(|a| a == "--demo");
    let perf_path = args.iter().position(|a| a == "--perf").and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("desk-rs [--demo] [--perf FILE] | record | moomoo | serve [--port N] [--demo] | fake-opend [PORT]\n  record   save today's IV snapshot for the watchlist (HIVG history) and the PNL book legs (after a moomoo sync)\n  moomoo   read your moomoo positions from OpenD once and print them (changes nothing)\n  serve    the finance page on http://127.0.0.1:8050 (moomoo holdings, priced from Yahoo, quant stats)\n  fake-opend  a stand-in OpenD with a demo account, for trying PNL SYNC\n  --demo   fake data, no network\n  --perf   log first-frame and per-key frame times (µs)");
        return Ok(());
    }
    // rustls (websocket TLS) needs one crypto provider chosen up front
    let _ = rustls::crypto::ring::default_provider().install_default();
    install_panic_hook();
    if args.get(1).is_some_and(|a| a == "record") {
        // the daily IV recorder (systemd timer): same sqlite file and rows as `desk record` in Python
        default_sigpipe();
        std::process::exit(record::main()?);
    }
    if args.get(1).is_some_and(|a| a == "moomoo") {
        default_sigpipe();
        std::process::exit(moomoo::cli()?);
    }
    if args.get(1).is_some_and(|a| a == "serve") {
        // http://127.0.0.1:8050: the finance page (finance.localhost through Caddy)
        return finance::main(&args[2..]);
    }
    if args.get(1).is_some_and(|a| a == "fake-opend") {
        let port = args.get(2).and_then(|p| p.parse().ok()).unwrap_or(11111);
        return moomoo::fake::main(port);
    }
    if args.iter().any(|a| a == "--get" || a == "--probe" || a == "--resolve") {
        default_sigpipe();
    }
    if let Some(i) = args.iter().position(|a| a == "--get") {
        // debugging: print one Yahoo JSON response (crumbed) through the same client
        return live::get_print(args.get(i + 1).map(String::as_str).unwrap_or(""));
    }
    if let Some(i) = args.iter().position(|a| a == "--probe") {
        // smoke test of the data layer without the TUI: quotes, history, search, options chain
        let sym = args.get(i + 1).cloned().unwrap_or("NVDA".into());
        return live::probe(&sym);
    }
    if let Some(i) = args.iter().position(|a| a == "--resolve") {
        // what typed text resolves to, without the TUI: --resolve SKHYNIX, --resolve 005930 KS
        return live::resolve_print(&args[i + 1..].join(" "));
    }
    let mut perf = Perf { file: perf_path.and_then(|p| std::fs::File::create(p).ok()) };

    let (tx, rx) = mpsc::channel::<Msg>();
    let mut terminal = ratatui::init();
    mouse_capture(true);
    TUI_ON.store(true, Ordering::Relaxed);
    let size = terminal.size()?;
    let mut app = if demo_mode {
        app::App::new_demo(size.width, size.height)
    } else {
        let req = live::spawn(tx.clone());
        app::App::new_live(size.width, size.height, req)
    };

    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            while let Ok(ev) = event::read() {
                if tx.send(Msg::Input(ev)).is_err() {
                    break;
                }
            }
        });
    }

    terminal.draw(|f| ui::draw(f, &mut app))?;
    perf.log(format!("first_frame_us {}", t0.elapsed().as_micros()));

    let tick = Duration::from_secs(2);
    let mut next_tick = Instant::now() + tick;
    let mut next_clock = Instant::now() + Duration::from_millis(250);
    let res = (|| -> anyhow::Result<()> {
        loop {
            let wait = next_tick.min(next_clock).saturating_duration_since(Instant::now());
            let first = match rx.recv_timeout(wait) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => break,
            };
            let started = Instant::now();
            let mut key_label: Option<String> = None;
            let mut dirty = false;
            // drain everything pending so a burst (typing, resize drag) costs one frame
            let mut pending: Vec<Msg> = first.into_iter().collect();
            while let Ok(m) = rx.try_recv() {
                pending.push(m);
            }
            for m in pending {
                match m {
                    Msg::Input(Event::Key(k)) if k.kind != KeyEventKind::Release => {
                        app.on_key(k);
                        key_label.get_or_insert_with(|| format!("{:?}", k.code));
                        dirty = true;
                    }
                    Msg::Input(Event::Resize(w, h)) => {
                        app.resize(w, h);
                        key_label.get_or_insert_with(|| format!("resize {w}x{h}"));
                        dirty = true;
                    }
                    Msg::Input(Event::Mouse(m)) => {
                        if app.on_mouse(m) {
                            key_label.get_or_insert_with(|| format!("mouse {:?}", m.kind));
                            dirty = true;
                        }
                    }
                    Msg::Input(_) => {}
                    Msg::Data(r) => {
                        app.on_data(r);
                        dirty = true;
                    }
                }
            }
            if app.quit {
                break;
            }
            let now = Instant::now();
            if now >= next_tick {
                if app.demo {
                    app.demo_tick();
                }
                next_tick = now + tick;
                dirty = true;
            }
            if now >= next_clock {
                next_clock = now + Duration::from_millis(250);
                dirty = true; // clock, flash fade, status message expiry
                app.live_tick(now);
                app.research_tick(now);
            }
            if dirty {
                let size = terminal.size()?;
                if app.shape.mode != app::Shape::of(size.width, size.height).mode
                    || app.shape.short != app::Shape::of(size.width, size.height).short
                    || app.shape.stack != app::Shape::of(size.width, size.height).stack
                {
                    app.resize(size.width, size.height);
                }
                terminal.draw(|f| ui::draw(f, &mut app))?;
                if let Some(k) = key_label {
                    perf.log(format!("event {k} us {}", started.elapsed().as_micros()));
                }
            }
        }
        Ok(())
    })();
    mouse_capture(false);
    ratatui::restore();
    res
}
