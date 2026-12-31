use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

thread_local! {
    static PANIC_PLACE: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(crate) fn remember_panic_places() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(location) = info.location() {
            let mut parts: Vec<&str> = location.file().rsplit(['/', '\\']).take(4).collect();
            parts.reverse();
            let place = format!("{}:{}", parts.join("/"), location.line());
            let _ = PANIC_PLACE.try_with(|last| last.replace(place));
        }
        previous(info);
    }));
}

pub(crate) fn catch<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let detail = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied());
        let words: Vec<&str> = detail.unwrap_or("no details").split_whitespace().collect();
        let detail = words.join(" ");
        let place = PANIC_PLACE.with(RefCell::take);
        Err(format!("{detail} at {place}"))
    })
}
