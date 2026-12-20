#![windows_subsystem = "windows"]

mod controller;
mod paint;
mod platform;
mod window;

use clear_app_data::{catalog::wide, scan::Roots};
use std::{io, ptr::null_mut, sync::mpsc};
use windows_sys::Win32::{System::Com::*, UI::WindowsAndMessaging::*};

fn run() -> io::Result<()> {
    let roots = Roots::detect()?;
    let window = window::Window::new()?;
    let (tx, rx) = mpsc::channel();
    let mut state = controller::State::new(window, roots, tx);
    state.start();
    let mut msg = MSG::default();
    loop {
        // SAFETY: only the GUI thread dispatches messages; the owned window is live
        // until WM_DESTROY posts WM_QUIT. Workers transfer values through the channel.
        match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => break,
            _ if msg.message == window::WAKE => {
                let mut redraw = false;
                // A modal dialog can consume wake messages while handling a worker
                // result. Drain both queues again before waiting for more input.
                while !state.quitting {
                    if let Some(event) = window::next_event() {
                        redraw |= state.input(event);
                    } else if let Ok(answer) = rx.try_recv() {
                        redraw |= state.receive(answer);
                    } else {
                        break;
                    }
                }
                if redraw && !state.quitting {
                    state.draw()
                }
            }
            _ => state.window.dispatch(&msg),
        }
    }
    paint::install(None);
    Ok(())
}
fn main() {
    // SAFETY: balanced STA lifetime for shell shortcuts and the Windows UI.
    unsafe {
        let hr = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32);
        let result = if hr < 0 {
            Err(io::Error::from_raw_os_error(hr))
        } else {
            run()
        };
        if let Err(e) = result {
            MessageBoxW(
                null_mut(),
                wide(&e.to_string()).as_ptr(),
                wide("Clear App Data").as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
        if hr >= 0 {
            CoUninitialize()
        }
    }
}
