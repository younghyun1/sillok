//! A bounded, interactive Today screen with IME input, local search and check-ins.
use iced::{
    Element, Fill, Task, Theme,
    widget::{button, column, container, row, scrollable, text, text_input},
};
use sillok_core::client::{Page, Ref};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch,js_name=sillokCanvas)]
    async fn receive(operation: &str, payload: &str, filter: &str) -> Result<JsValue, JsValue>;
}

#[derive(Default)]
struct Model {
    page: Option<Page>,
    title: String,
    filter: String,
    generation: u64,
    failed: bool,
    writing: bool,
}

#[derive(Debug, Clone)]
enum Event {
    Add,
    Capture(String),
    Search(String),
    Check(Ref),
    Refresh,
    Received(u64, bool, Option<String>),
}

/// Retain only the newest query and one pending edit result.
fn fetch(state: &mut Model, operation: &'static str, payload: String) -> Task<Event> {
    state.generation = state.generation.wrapping_add(1);
    let generation = state.generation;
    let filter = state.filter.clone();
    let write = operation != "page";
    state.writing |= write;
    Task::perform(
        async move {
            let raw = match receive(operation, &payload, &filter).await {
                Ok(value) => value.as_string(),
                Err(_) => None,
            };
            Event::Received(generation, write, raw)
        },
        std::convert::identity,
    )
}

/// The comparison contains no account, enrollment, export or private browser profile controls.
fn update(state: &mut Model, event: Event) -> Task<Event> {
    match event {
        Event::Capture(value) => state.title = value,
        Event::Add if !state.writing && !state.title.trim().is_empty() => {
            let title = state.title.trim().to_owned();
            return fetch(state, "add", title);
        }
        Event::Search(value) => {
            state.filter = value;
            return fetch(state, "page", String::new());
        }
        Event::Check(key) if !state.writing => {
            let body = match serde_json::to_string(&key) {
                Ok(value) => value,
                Err(_) => {
                    state.failed = true;
                    return Task::none();
                }
            };
            return fetch(state, "check", body);
        }
        Event::Refresh => return fetch(state, "page", String::new()),
        Event::Received(generation, write, raw) => {
            if write {
                state.writing = false;
            }
            if generation != state.generation {
                if write {
                    return fetch(state, "page", String::new());
                }
                return Task::none();
            }
            let Some(json) = raw else {
                state.failed = true;
                return Task::none();
            };
            match serde_json::from_str(&json) {
                Ok(value) => {
                    state.page = Some(value);
                    state.failed = false;
                    if write {
                        state.title.clear();
                    }
                }
                Err(_) => state.failed = true,
            }
        }
        _ => {}
    }
    Task::none()
}

/// Keep the same number of visible rows as the DOM query. Draw only a bounded slice of the timeline.
fn view(state: &Model) -> Element<'_, Event> {
    let input = text_input("Add a task", &state.title)
        .on_input(Event::Capture)
        .on_submit(Event::Add)
        .padding(10);
    let search = text_input("Search", &state.filter)
        .on_input(Event::Search)
        .padding(10);
    let mut list = column![
        text("Today").size(26),
        search,
        row![input, button("Add").on_press(Event::Add)].spacing(12)
    ]
    .spacing(12);
    if state.failed {
        list = list.push(button("Retry").on_press(Event::Refresh));
    }
    let mut timeline = column![text("Timeline").size(20)].spacing(16);
    if let Some(page) = &state.page {
        for card in &page.items {
            let line = row![
                button("Done").on_press(Event::Check(card.key)),
                text(card.title.as_str()).size(16)
            ]
            .align_y(iced::Center)
            .spacing(10);
            list = list.push(line);
        }
        for item in page
            .timeline
            .iter()
            .filter(|tick| tick.planned.is_some())
            .take(32)
        {
            let label = match &item.planned {
                Some(slot) => format!("{}  {}", slot.slot.wall.strftime("%H:%M"), item.label),
                None => continue,
            };
            timeline = timeline.push(text(label).size(14));
        }
    } else {
        list = list.push(text("Opening local example…"));
    }
    let content = row![
        scrollable(list).width(Fill).height(Fill),
        scrollable(timeline).width(264).height(Fill)
    ]
    .spacing(24);
    container(content)
        .width(Fill)
        .height(Fill)
        .padding(24)
        .into()
}

/// Initialize after the JS bridge is installed. The browser owns the event loop.
#[wasm_bindgen]
pub fn start() -> Result<(), JsError> {
    let program = iced::application(
        || (Model::default(), Task::done(Event::Refresh)),
        update,
        view,
    )
    .title("Sillok · canvas comparison")
    .theme(Theme::Light);
    match program.run() {
        Ok(()) => Ok(()),
        Err(_) => Err(JsError::new("Renderer stopped.")),
    }
}
