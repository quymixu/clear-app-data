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
    let result = message_loop(&mut state, rx);
    paint::install(None);
    result
}

fn message_loop(
    state: &mut controller::State,
    rx: mpsc::Receiver<controller::Answer>,
) -> io::Result<()> {
    let mut msg = MSG::default();
    loop {
        // SAFETY: only the GUI thread dispatches messages; the owned window is live
        // until WM_DESTROY posts WM_QUIT. Workers transfer values through the channel.
        match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => break,
            _ if msg.message != window::WAKE => state.window.dispatch(&msg),
            _ => {}
        }
        // Native menus and scroll tracking can consume WAKE in a nested loop.
        // Always drain pending work when control returns to the outer loop.
        let mut redraw = false;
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
    Ok(())
}

#[test]
fn input_survives_a_wake_consumed_by_a_nested_loop() {
    let window = window::Window::new().unwrap();
    let hwnd = window.hwnd;
    let (tx, rx) = mpsc::channel();
    let mut state = controller::State::new(window, Roots::detect().unwrap(), tx);
    // SAFETY: only this thread's hidden test window receives these messages.
    unsafe {
        SendMessageW(hwnd, WM_SIZE, 0, 0);
        let mut msg = MSG::default();
        assert_ne!(
            PeekMessageW(&mut msg, hwnd, window::WAKE, window::WAKE, PM_REMOVE),
            0
        );
        DispatchMessageW(&msg);
        assert_ne!(PostMessageW(hwnd, WM_CLOSE, 0, 0), 0);
        PostQuitMessage(0);
    }
    message_loop(&mut state, rx).unwrap();
    assert!(state.quitting);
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
