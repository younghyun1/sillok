//! Window bootstrap, OS activation and one bounded async executor.

use super::{
    events::{Message, Ui},
    model::App,
};
use crate::icon;
use iced::{Element, Executor, Size, window};
use sillok::{local::activation, storage::path::default_store_path};
use std::{path::PathBuf, process::ExitCode, sync::Arc};

/// The application has a short I/O lane. A default per-core runtime would retain many idle stacks.
struct Worker(tokio::runtime::Runtime);

impl Executor for Worker {
    fn new() -> std::io::Result<Self> {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(4)
            .enable_all()
            .thread_name("sillok-ui-io")
            .build()
        {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        Ok(Self(runtime))
    }
    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        drop(self.0.spawn(future));
    }
    fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        self.0.block_on(future)
    }
    fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self.0.enter();
        f()
    }
}

/// Decode only small, embedded assets. The 1280 square original is never resident.
pub fn mark(bytes: &[u8]) -> Option<image::RgbaImage> {
    match image::load_from_memory_with_format(bytes, image::ImageFormat::Png) {
        Ok(image) => Some(image.into_rgba8()),
        Err(_) => {
            tracing::warn!(kind = "embedded_png", "Cannot load application icon");
            None
        }
    }
}

/// Handle an OS notification without starting an event loop.
pub fn run() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let path = match args.next() {
        Some(value) if value == "--store" => match args.next() {
            Some(path) => PathBuf::from(path),
            None => return ExitCode::from(2),
        },
        Some(value) => {
            let action = if value == "--activate" {
                args.next()
            } else {
                Some(value)
            };
            let uri = match action.as_ref().and_then(|s| s.to_str()) {
                Some(v) if args.next().is_none() => v,
                _ => return ExitCode::from(2),
            };
            return match activation::activate(uri) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    tracing::warn!(code = error.code(), "Reminder action was unavailable");
                    ExitCode::FAILURE
                }
            };
        }
        None => match std::env::var_os("SILLOK_STORE") {
            Some(value) if !value.is_empty() => PathBuf::from(value),
            _ => match default_store_path() {
                Ok(path) => path,
                Err(error) => {
                    tracing::error!(code = error.code(), "Cannot resolve profile path");
                    return ExitCode::FAILURE;
                }
            },
        },
    };
    let image = mark(include_bytes!("../../../../assets/brand/sillok-128.png"));
    let icon = image.and_then(
        |value| match window::icon::from_rgba(value.into_raw(), 128, 128) {
            Ok(icon) => Some(icon),
            Err(_) => None,
        },
    );
    let path: Arc<std::path::Path> = Arc::from(path);
    let app = iced::application(move || App::new(Arc::clone(&path)), App::update, view)
        .title("Sillok")
        .font(icon::FONT)
        .executor::<Worker>()
        .subscription(App::subscriptions)
        .theme(App::theme)
        .scale_factor(|app: &App| app.preferences.scale())
        .window(window::Settings {
            // UI Automation must subclass the window before its first presentation.
            visible: false,
            exit_on_close_request: false,
            size: Size::new(1232., 782.),
            min_size: Some(Size::new(356., 440.)),
            icon,
            ..Default::default()
        })
        .centered()
        .antialiasing(true);
    match app.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let kind = match error {
                iced::Error::ExecutorCreationFailed(_) => "executor",
                iced::Error::GraphicsCreationFailed(_) => "graphics",
                iced::Error::WindowCreationFailed(_) => "window",
            };
            tracing::error!(kind, "Could not run desktop");
            ExitCode::FAILURE
        }
    }
}

/// Only widget intents are cloneable. Completed pages and application errors move exactly once.
fn view(app: &App) -> Element<'_, Message> {
    let tree: Element<'_, Ui> = crate::view::shell::view(app);
    tree.map(Message::Ui)
}
