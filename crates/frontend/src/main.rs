//! PostHu-SGX: SDL3 desktop app.
//!
//!   posthu-sgx [card image (.pce/.sgx) or CD image (.cue/.chd)]
//!
//! Without a file the menu opens to choose one; dropping a file on the
//! window also loads it. Esc (or a gamepad's Guide button or right-stick
//! click) opens the menu: open and recent games, save states, reset,
//! screenshots, and video, control (including remapping) and system
//! settings, which are saved to the settings file. Settings, backup RAM,
//! save states and screenshots live in the data directory (see `config`).
//!
//! Default pad keys: arrow keys, X = I, Z = II, Right Shift or Backspace =
//! Select, Enter = Run; with a 6-button pad, A, S, D, F = III-VI. Gamepad:
//! d-pad or left stick, East (B/○) = I, South (A/×) = II, Back = Select,
//! Start = Run; West, North and the shoulder buttons = III-VI.
//!
//! Hotkeys: F5 save state, F7 load state, 0-9 choose the state slot, P pause,
//! Tab (held) fast-forward, R (held; gamepad: left trigger) rewind, F3 reset, F2 screenshot, F6 scale mode,
//! F4 signal (composite / RGB / palette file), F8 filter (sharp / smooth / CRT), F9 aspect, F11 fullscreen, F12 debugger, F1 key help,
//! Esc menu. The debugger opens in its own window; see `debugger`.
//!
//! Modules: `app` (the app's state, events, and running and drawing a
//! frame), `session` (the loaded game and its files), `audio`, `video`
//! (drawing), `menu`, `debugger`, `config` (settings), `input` (key and
//! button bindings), `crt` (the CRT filter) and `font`.

// Release builds on Windows are window apps, without a console window;
// fatal errors are shown in a message box instead.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod audio;
mod config;
mod crt;
mod debugger;
mod font;
mod input;
mod menu;
mod session;
mod video;

use app::App;
use audio::Audio;
use session::Session;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use video::{DebugWindow, Layers};

/// Frame rate of the PC Engine: 21.477 MHz master clock / (1365 × 263) ≈ 59.826 Hz.
const FRAME_TIME: Duration = Duration::from_nanos(16_715_140);
const INITIAL_SCALE: u32 = 3;

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    if arg.as_deref() == Some("--version") {
        println!("PostHu-SGX {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let path = arg.map(PathBuf::from);
    match run(path.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            if cfg!(windows) {
                let _ = sdl3::messagebox::show_simple_message_box(
                    sdl3::messagebox::MessageBoxFlag::ERROR,
                    "PostHu-SGX",
                    &msg,
                    None,
                );
            }
            ExitCode::FAILURE
        }
    }
}

fn run(path: Option<&Path>) -> Result<(), String> {
    // Names the app to the desktop and sound system before SDL starts.
    let _ = sdl3::set_app_metadata(
        Some("PostHu-SGX"),
        Some(env!("CARGO_PKG_VERSION")),
        Some(video::APP_ID),
    );
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let mut session: Option<Session> = None;
    let mut app = App::new(path, &mut session, &sdl);

    let video = sdl.video().map_err(|e| e.to_string())?;
    let mut window = video
        .window(
            &app.title(session.as_ref()),
            320 * INITIAL_SCALE,
            240 * INITIAL_SCALE,
        )
        .resizable()
        .high_pixel_density()
        .build()
        .map_err(|e| e.to_string())?;
    video::set_icon(&mut window);
    let mut canvas = window.into_canvas();
    let creator = canvas.texture_creator();
    let mut layers = Layers::new(&creator);
    let mut events = sdl.event_pump().map_err(|e| e.to_string())?;
    let mut audio = match Audio::open(&sdl) {
        Ok(audio) => Some(audio),
        Err(e) => {
            eprintln!("no audio ({e}); running without sound");
            None
        }
    };
    let mut debug_window: Option<DebugWindow> = None;

    let started = Instant::now();
    let mut next_frame = Instant::now();
    'running: loop {
        for event in events.poll_iter() {
            if app.event(
                event,
                &mut session,
                &mut canvas,
                audio.as_ref(),
                &layers.overlay,
                debug_window.as_ref(),
            ) {
                break 'running;
            }
        }
        app.update(&mut session, audio.as_ref(), &video, &mut debug_window);
        let focused = canvas.window().has_input_focus();
        let frame = app.step(
            &mut session,
            &events.keyboard_state(),
            focused,
            audio.as_ref(),
        );
        app.draw(
            session.as_ref(),
            frame.rewinding,
            &mut canvas,
            &mut layers,
            debug_window.as_mut(),
        )?;

        // Pacing: the audio queue sets the speed while a game runs at
        // normal speed; otherwise (menu, pause, fast-forward, no audio
        // device) the frame clock does and sound is dropped.
        match (&mut audio, session.as_mut()) {
            (Some(audio), Some(s)) if frame.running && !frame.fast && !frame.rewinding => {
                audio.push(s);
                audio.wait();
                continue;
            }
            (_, Some(s)) => {
                let mut discard = Vec::new();
                s.drain_audio(&mut discard);
            }
            _ => {}
        }
        if frame.fast {
            next_frame = Instant::now();
            continue;
        }
        next_frame += FRAME_TIME;
        let now = Instant::now();
        if next_frame > now {
            std::thread::sleep(next_frame - now);
        } else if now - next_frame > FRAME_TIME * 4 {
            next_frame = now; // fell far behind (e.g. window dragged): don't race to catch up
        }
    }
    if let Some(s) = &mut session {
        s.save_bram();
        if std::env::var_os("POSTHU_STATS").is_some() {
            let secs = started.elapsed().as_secs_f64();
            let frames = s.system.frame_count();
            eprintln!(
                "{frames} frames in {secs:.2} s = {:.2} fps",
                frames as f64 / secs
            );
        }
    }
    Ok(())
}
