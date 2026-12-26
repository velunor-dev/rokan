use std::thread::{Builder, JoinHandle};

#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Like `thread::spawn`, but with a `name` argument.
pub fn spawn_named<F, T, S>(name: S, f: F) -> std::io::Result<JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
    S: Into<String>,
{
    #[cfg(test)]
    if FAIL_NEXT.replace(false) {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    Builder::new().name(name.into()).spawn(f)
}
