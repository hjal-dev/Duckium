use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{LazyLock, Mutex};
use std::thread::JoinHandle;

pub(crate) enum Command {
    Wake,
    UseCpuOutput,
    Stop,
    Resize(u32, u32),
    Load(String),
    Script(String),
    MouseMove(f32, f32),
    MouseButton(i32, bool, f32, f32),
    MouseLeave,
    Wheel(f64, f64, f32, f32),
    Scroll(f32, f32, f32, f32),
    Key(bool, String, String, u32),
}

pub(crate) struct Running {
    pub(crate) commands: Sender<Command>,
    pub(crate) thread: JoinHandle<()>,
}

pub(crate) struct FrameInfo {
    pub(crate) name: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
    pub(crate) sequence: u64,
}

pub(crate) static RUNNING: LazyLock<Mutex<Option<Running>>> = LazyLock::new(|| Mutex::new(None));
pub(crate) static MESSAGES: LazyLock<Mutex<VecDeque<String>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));
pub(crate) static WARNINGS: LazyLock<Mutex<VecDeque<String>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));
pub(crate) static FRAME: LazyLock<Mutex<FrameInfo>> =
    LazyLock::new(|| Mutex::new(FrameInfo { name: String::new(), width: 0, height: 0, pixels: Vec::new(), sequence: 0 }));
pub(crate) static LAST_ERROR: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));
pub(crate) static FRAME_CALLBACKS: LazyLock<Mutex<Vec<Box<dyn Fn() + Send + 'static>>>> = LazyLock::new(|| Mutex::new(Vec::new()));
pub(crate) static CPU_OUTPUT: AtomicBool = AtomicBool::new(false);
pub(crate) static FRAME_COUNT: AtomicU64 = AtomicU64::new(0);
pub(crate) static RELOAD_COUNT: AtomicU32 = AtomicU32::new(0);
pub(crate) static STATUS: AtomicI32 = AtomicI32::new(0);
pub(crate) static CURSOR: AtomicI32 = AtomicI32::new(0);
pub(crate) static SCALE_BITS: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub(crate) fn page_scale() -> f32 {
    f32::from_bits(SCALE_BITS.load(Ordering::Acquire))
}

pub(crate) fn set_error(text: String) {
    if let Ok(mut error) = LAST_ERROR.lock() {
        *error = text;
    }
}

pub(crate) fn add_warning(text: String) {
    if let Ok(mut warnings) = WARNINGS.lock() {
        warnings.push_back(text);
    }
}

pub(crate) fn send(command: Command) -> bool {
    if let Ok(running) = RUNNING.lock()
        && let Some(running) = running.as_ref()
    {
        return running.commands.send(command).is_ok();
    }
    false
}
