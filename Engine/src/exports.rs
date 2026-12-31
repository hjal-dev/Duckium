use std::collections::VecDeque;
use std::ffi::{CStr, c_char};
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;

use url::Url;

use crate::failure::catch;
use crate::page::run;
use crate::state::{
    CURSOR, Command, FRAME, FRAME_CALLBACKS, FRAME_COUNT, LAST_ERROR, MESSAGES, RELOAD_COUNT, RUNNING, Running, SCALE_BITS, STATUS,
    WARNINGS, send, set_error,
};

unsafe fn read_text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text).to_string_lossy().into_owned() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_start(url: *const c_char, width: i32, height: i32, game_frames: i32) -> i32 {
    let url_text = unsafe { read_text(url) };
    let url = match Url::parse(&url_text) {
        Ok(url) => url,
        Err(error) => {
            set_error(format!("the page address isn't valid: {error}"));
            return 0;
        }
    };
    if width <= 0 || height <= 0 {
        set_error("size must be at least 1x1".to_string());
        return 0;
    }
    let mut running = match RUNNING.lock() {
        Ok(running) => running,
        Err(_) => return 0,
    };
    if running.is_some() {
        set_error("already running".to_string());
        return 0;
    }
    FRAME_COUNT.store(0, Ordering::Release);
    if let Ok(mut messages) = MESSAGES.lock() {
        messages.clear();
    }
    let (commands, inbox) = channel::<Command>();
    let waker_commands = commands.clone();
    let spawned = std::thread::Builder::new().name("Duckium".to_string()).stack_size(8 * 1024 * 1024).spawn(move || {
        let result = catch(|| {
            run(url, width as u32, height as u32, game_frames != 0, waker_commands, inbox);
            Ok(())
        });
        if let Err(error) = result {
            set_error(format!("Duckium thread panicked: {error}"));
            STATUS.store(-1, Ordering::Release);
        }
    });
    match spawned {
        Ok(thread) => {
            *running = Some(Running { commands, thread });
            1
        }
        Err(error) => {
            set_error(format!("couldn't start thread: {}", error));
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_stop() {
    let running = match RUNNING.lock() {
        Ok(mut running) => running.take(),
        Err(_) => None,
    };
    if let Some(running) = running {
        let _ = running.commands.send(Command::Stop);
        let _ = running.thread.join();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_status() -> i32 {
    STATUS.load(Ordering::Acquire)
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_reload_count() -> u32 {
    RELOAD_COUNT.load(Ordering::Acquire)
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_cursor() -> i32 {
    CURSOR.load(Ordering::Acquire)
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_set_scale(scale: f32) {
    if scale.is_finite() && scale > 0.0 {
        SCALE_BITS.store(scale.to_bits(), Ordering::Release);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_resize(width: i32, height: i32) {
    if width > 0 && height > 0 {
        send(Command::Resize(width as u32, height as u32));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_load(url: *const c_char) {
    let url = unsafe { read_text(url) };
    STATUS.store(1, Ordering::Release);
    if !send(Command::Load(url)) {
        STATUS.store(-1, Ordering::Release);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_run_script(script: *const c_char) {
    let script = unsafe { read_text(script) };
    send(Command::Script(script));
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_mouse_move(x: f32, y: f32) {
    send(Command::MouseMove(x, y));
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_mouse_button(button: i32, down: i32, x: f32, y: f32) {
    send(Command::MouseButton(button, down != 0, x, y));
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_mouse_leave() {
    send(Command::MouseLeave);
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_wheel(dx: f64, dy: f64, x: f32, y: f32) {
    send(Command::Wheel(dx, dy, x, y));
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_scroll(dx: f32, dy: f32, x: f32, y: f32) {
    send(Command::Scroll(dx, dy, x, y));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_key(down: i32, key: *const c_char, code: *const c_char, modifiers: u32) {
    let key = unsafe { read_text(key) };
    let code = unsafe { read_text(code) };
    send(Command::Key(down != 0, key, code, modifiers));
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_begin_frame() {
    let callbacks: Vec<Box<dyn Fn() + Send + 'static>> = match FRAME_CALLBACKS.lock() {
        Ok(mut callbacks) => callbacks.drain(..).collect(),
        Err(_) => return,
    };
    for callback in callbacks.iter() {
        callback();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_frame_count() -> u64 {
    FRAME_COUNT.load(Ordering::Acquire)
}

fn write_utf16(text: &str, buffer: *mut u16, capacity: i32) -> i32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if buffer.is_null() || capacity <= wide.len() as i32 {
        return -(wide.len() as i32 + 1);
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr(), buffer, wide.len());
        *buffer.add(wide.len()) = 0;
    }
    wide.len() as i32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_frame_texture(name: *mut u16, capacity: i32, width: *mut i32, height: *mut i32) -> i32 {
    let frame = match FRAME.lock() {
        Ok(frame) => frame,
        Err(_) => return 0,
    };
    if !width.is_null() {
        unsafe { *width = frame.width as i32 };
    }
    if !height.is_null() {
        unsafe { *height = frame.height as i32 };
    }
    write_utf16(&frame.name, name, capacity)
}

#[unsafe(no_mangle)]
pub extern "C" fn duckium_use_cpu_output() {
    if !crate::state::CPU_OUTPUT.swap(true, Ordering::AcqRel) {
        send(Command::UseCpuOutput);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_copy_pixels(pixels: *mut u8, width: i32, height: i32, sequence: u64) -> u64 {
    let Ok(frame) = FRAME.lock() else { return 0 };
    if pixels.is_null()
        || frame.pixels.is_empty()
        || frame.width as i32 != width
        || frame.height as i32 != height
        || frame.sequence == sequence
    {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(frame.pixels.as_ptr(), pixels, frame.pixels.len()) };
    frame.sequence
}

fn next_text(queue: &Mutex<VecDeque<String>>, buffer: *mut u16, capacity: i32) -> i32 {
    let Ok(mut texts) = queue.lock() else { return 0 };
    let Some(text) = texts.front() else { return 0 };
    let written = write_utf16(text, buffer, capacity);
    if written >= 0 {
        texts.pop_front();
    }
    written
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_next_message(buffer: *mut u16, capacity: i32) -> i32 {
    next_text(&MESSAGES, buffer, capacity)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_next_warning(buffer: *mut u16, capacity: i32) -> i32 {
    next_text(&WARNINGS, buffer, capacity)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn duckium_last_error(buffer: *mut u16, capacity: i32) -> i32 {
    let error = match LAST_ERROR.lock() {
        Ok(error) => error.clone(),
        Err(_) => String::new(),
    };
    write_utf16(&error, buffer, capacity)
}
