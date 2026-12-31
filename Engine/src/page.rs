use std::rc::Rc;
use std::str::FromStr;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use dpi::PhysicalSize;
use euclid::Scale;
use servo::{
    Code, ConsoleLogLevel, Cursor, DevicePoint, EventLoopWaker, InputEvent, Key, KeyState, KeyboardEvent, LoadStatus, Location, Modifiers,
    MouseButton, MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, Opts, Preferences, RefreshDriver,
    ServoBuilder, UserContentManager, UserScript, WebView, WebViewBuilder, WebViewDelegate, WheelDelta, WheelEvent, WheelMode,
};
use url::Url;

use crate::context::DuckiumContext;
use crate::failure::remember_panic_places;
use crate::state::{
    CURSOR, Command, FRAME, FRAME_CALLBACKS, FRAME_COUNT, MESSAGES, RELOAD_COUNT, STATUS, add_warning, page_scale, set_error,
};

const BLANK_PAGE: &str = "about:blank";
const OPEN_PAGE_WAIT: Duration = Duration::from_millis(8);
const CLOSED_PAGE_WAIT: Duration = Duration::from_millis(250);
const MESSAGE_PREFIX: &str = "\u{1}duckium:";

const BRIDGE_SCRIPT: &str = "(function () { if (window.duckium) { return; } window.duckium = { send: function (name, arg) { console.log('\\u0001duckium:' + JSON.stringify(arg === undefined ? [name] : [name, arg])); } }; })();";

#[derive(Clone)]
struct Waker {
    commands: Sender<Command>,
}

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        let _ = self.commands.send(Command::Wake);
    }
}

struct GameRefreshDriver;

impl RefreshDriver for GameRefreshDriver {
    fn observe_next_frame(&self, start_frame_callback: Box<dyn Fn() + Send + 'static>) {
        if let Ok(mut callbacks) = FRAME_CALLBACKS.lock() {
            callbacks.push(start_frame_callback);
        }
    }
}

struct Delegate {
    context: Rc<DuckiumContext>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        webview.paint();
        servo::RenderingContext::present(&*self.context);
        let (width, height) = self.context.output_size();
        if width > 0
            && let Ok(mut frame) = FRAME.lock()
            && frame.pixels.is_empty()
        {
            frame.name = self.context.output_name();
            frame.width = width;
            frame.height = height;
        }
        FRAME_COUNT.store(self.context.frames(), Ordering::Release);
    }

    fn notify_load_status_changed(&self, _webview: WebView, status: LoadStatus) {
        match status {
            LoadStatus::Complete => STATUS.store(2, Ordering::Release),
            _ => STATUS.store(1, Ordering::Release),
        }
    }

    fn notify_cursor_changed(&self, _webview: WebView, cursor: Cursor) {
        let code = match cursor {
            Cursor::Pointer => 1,
            Cursor::Text => 2,
            Cursor::None => 3,
            _ => 0,
        };
        CURSOR.store(code, Ordering::Release);
    }

    fn show_console_message(&self, _webview: WebView, _level: ConsoleLogLevel, message: String) {
        if let Some(rest) = message.strip_prefix(MESSAGE_PREFIX)
            && let Ok(mut messages) = MESSAGES.lock()
        {
            messages.push_back(rest.to_string());
        }
    }
}

fn modifiers_from(bits: u32) -> Modifiers {
    let mut modifiers = Modifiers::empty();
    if bits & 1 != 0 {
        modifiers |= Modifiers::SHIFT;
    }
    if bits & 2 != 0 {
        modifiers |= Modifiers::CONTROL;
    }
    if bits & 4 != 0 {
        modifiers |= Modifiers::ALT;
    }
    if bits & 8 != 0 {
        modifiers |= Modifiers::META;
    }
    modifiers
}

fn button_from(button: i32) -> MouseButton {
    match button {
        1 => MouseButton::Secondary,
        2 => MouseButton::Auxiliary,
        _ => MouseButton::Primary,
    }
}

fn handle(webview: &WebView, command: Command) {
    match command {
        Command::Wake | Command::UseCpuOutput | Command::Stop => {}
        Command::Resize(width, height) => webview.resize(PhysicalSize { width, height }),
        Command::Load(url) => match Url::parse(&url) {
            Ok(url) => webview.load(url),
            Err(error) => set_error(format!("the page address isn't valid: {error}")),
        },
        Command::Script(script) => webview.evaluate_javascript(script, |_| {}),
        Command::MouseMove(x, y) => {
            let point = DevicePoint::new(x, y);
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())));
        }
        Command::MouseButton(button, down, x, y) => {
            let point = DevicePoint::new(x, y);
            let action = if down { MouseButtonAction::Down } else { MouseButtonAction::Up };
            let event = MouseButtonEvent::new(action, button_from(button), point.into());
            webview.notify_input_event(InputEvent::MouseButton(event));
        }
        Command::MouseLeave => {
            let event = MouseLeftViewportEvent { focus_moving_to_another_iframe: false };
            webview.notify_input_event(InputEvent::MouseLeftViewport(event));
        }
        Command::Wheel(dx, dy, x, y) => {
            let delta = WheelDelta { x: dx, y: dy, z: 0.0, mode: WheelMode::DeltaPixel };
            let point = DevicePoint::new(x, y);
            webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(delta, point.into(), Modifiers::empty())));
        }
        Command::Scroll(dx, dy, x, y) => {
            let delta = servo::DeviceVector2D::new(dx, dy);
            let point = DevicePoint::new(x, y);
            webview.notify_scroll_event(servo::Scroll::Delta(delta.into()), point.into());
        }
        Command::Key(down, key, code, modifiers) => {
            let key = Key::from_str(&key).unwrap_or(Key::Character(key));
            let code = Code::from_str(&code).unwrap_or(Code::Unidentified);
            let event = keyboard_types::KeyboardEvent {
                state: if down { KeyState::Down } else { KeyState::Up },
                key,
                code,
                location: Location::Standard,
                modifiers: modifiers_from(modifiers),
                repeat: false,
                is_composing: false,
            };
            webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new(event)));
        }
    }
}

fn make_context(opened: u32, size: PhysicalSize<u32>, game_frames: bool) -> Result<Rc<DuckiumContext>, String> {
    let refresh: Option<Rc<dyn RefreshDriver>> = if game_frames { Some(Rc::new(GameRefreshDriver)) } else { None };
    let context = DuckiumContext::new(size, refresh, format!("Duckium_{}_{}", std::process::id(), opened))?;
    Ok(Rc::new(context))
}

fn close_page() {
    if let Ok(mut frame) = FRAME.lock() {
        frame.name.clear();
        frame.pixels = Vec::new();
        frame.width = 0;
        frame.height = 0;
    }
    if let Ok(mut callbacks) = FRAME_CALLBACKS.lock() {
        callbacks.clear();
    }
    if let Ok(mut messages) = MESSAGES.lock() {
        messages.clear();
    }
    CURSOR.store(0, Ordering::Release);
}

pub(crate) fn run(url: Url, width: u32, height: u32, game_frames: bool, commands: Sender<Command>, inbox: Receiver<Command>) {
    remember_panic_places();
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    STATUS.store(1, Ordering::Release);

    let mut size = PhysicalSize { width, height };
    let mut opened = 1;
    let mut context = match make_context(opened, size, game_frames) {
        Ok(context) => Some(context),
        Err(error) => {
            set_error(error);
            STATUS.store(-1, Ordering::Release);
            return;
        }
    };

    let opts = Opts { ignore_certificate_errors: true, ..Default::default() };
    let preferences = Preferences { gfx_subpixel_text_antialiasing_enabled: false, ..Default::default() };
    let servo = ServoBuilder::default().opts(opts).preferences(preferences).event_loop_waker(Box::new(Waker { commands })).build();

    let user_content = Rc::new(UserContentManager::new(&servo));
    user_content.add_script(Rc::new(UserScript::new(BRIDGE_SCRIPT.to_string(), None)));

    let open = |url: Url, context: &Rc<DuckiumContext>| {
        let delegate = Rc::new(Delegate { context: context.clone() });
        let webview = WebViewBuilder::new(&servo, context.clone())
            .url(url)
            .hidpi_scale_factor(Scale::new(page_scale()))
            .delegate(delegate)
            .user_content_manager(user_content.clone())
            .build();
        webview.set_focused(true);
        webview
    };
    let mut requested = url.clone();
    let mut webview = context.as_ref().map(|context| open(url, context));

    loop {
        let mut stop = false;
        let mut waiting = Vec::new();
        let wait = if webview.is_some() { OPEN_PAGE_WAIT } else { CLOSED_PAGE_WAIT };
        match inbox.recv_timeout(wait) {
            Ok(command) => waiting.push(command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => stop = true,
        }
        while let Ok(command) = inbox.try_recv() {
            waiting.push(command);
        }
        for command in waiting {
            match command {
                Command::Stop => stop = true,
                Command::UseCpuOutput => {
                    if let (Some(webview), Some(context)) = (&webview, &context) {
                        let delegate = Delegate { context: context.clone() };
                        delegate.notify_new_frame_ready(webview.clone());
                    }
                }
                Command::Load(address) if address == BLANK_PAGE => {
                    webview = None;
                    context = None;
                    close_page();
                }
                Command::Load(address) if webview.is_none() => match Url::parse(&address) {
                    Ok(url) => {
                        opened += 1;
                        match make_context(opened, size, game_frames) {
                            Ok(made) => {
                                requested = url.clone();
                                webview = Some(open(url, &made));
                                context = Some(made);
                            }
                            Err(error) => {
                                set_error(error);
                                STATUS.store(-1, Ordering::Release);
                            }
                        }
                    }
                    Err(error) => set_error(format!("the page address isn't valid: {error}")),
                },
                command => {
                    if let Command::Resize(width, height) = &command {
                        size = PhysicalSize { width: *width, height: *height };
                    }
                    if let Some(webview) = &webview {
                        handle(webview, command);
                    }
                }
            }
        }
        if stop {
            break;
        }
        servo.spin_event_loop();

        let Some(failed) = context.take_if(|context| context.failure().is_some()) else { continue };
        let failure = failed.failure().unwrap_or_default();
        let address = webview.take().and_then(|webview| webview.url()).unwrap_or_else(|| requested.clone());
        let used_angle = failed.uses_angle();
        drop(failed);
        close_page();
        if used_angle {
            set_error(failure);
            STATUS.store(-1, Ordering::Release);
            continue;
        }

        opened += 1;
        match make_context(opened, size, game_frames) {
            Ok(made) => {
                add_warning(format!("Switched to ANGLE and reloaded the page. {failure}"));
                STATUS.store(1, Ordering::Release);
                RELOAD_COUNT.fetch_add(1, Ordering::AcqRel);
                webview = Some(open(address, &made));
                context = Some(made);
            }
            Err(error) => {
                set_error(format!("{failure}. {error}"));
                STATUS.store(-1, Ordering::Release);
            }
        }
    }

    drop(webview);
    drop(context);
    drop(servo);
    if let Ok(mut callbacks) = FRAME_CALLBACKS.lock() {
        callbacks.clear();
    }
    STATUS.store(0, Ordering::Release);
}
