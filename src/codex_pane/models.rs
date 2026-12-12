//! Codex model & reasoning-effort picker, backed by `codex app-server`'s `model/list`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AnyElement, App, ClickEvent, Context, Window, div, prelude::*};
use kynex_core::claude::session::ModelInfo;
use kynex_core::codex::app_server;
use kynex_core::toasts::Toast;

use super::{CodexChatEvent, CodexPane};
use crate::theme::theme;
use crate::ui::{Icon, icon, menu_item};

/// Built-in fallback until `codex app-server`'s `model/list` arrives.
const FALLBACK_MODELS: [(&str, &str); 5] = [
    ("", "Default"),
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-5.3-codex", "GPT-5.3 Codex"),
    ("gpt-5.2-codex", "GPT-5.2 Codex"),
    ("gpt-5.4-mini", "GPT-5.4 Mini"),
];

static MODEL_LIST: Mutex<Option<Vec<ModelInfo>>> = Mutex::new(None);
static MODELS_FETCHING: AtomicBool = AtomicBool::new(false);

fn known() -> Option<Vec<ModelInfo>> {
    MODEL_LIST.lock().ok()?.clone()
}

pub fn models() -> Vec<ModelInfo> {
    known().unwrap_or_else(|| {
        FALLBACK_MODELS
            .iter()
            .map(|(id, name)| ModelInfo {
                value: if id.is_empty() { "default".into() } else { id.to_string() },
                name: name.to_string(),
                description: String::new(),
                efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
            })
            .collect()
    })
}

pub fn current_model(saved: &str) -> Option<ModelInfo> {
    let value = if saved.is_empty() { "default" } else { saved };
    known()?.into_iter().find(|m| m.value == value)
}

pub fn model_label(saved: &str) -> String {
    match current_model(saved) {
        Some(m) if saved.is_empty() => match m.description.split(" · ").next().filter(|s| !s.is_empty()) {
            Some(resolved) if m.description.contains(" · ") => format!("Default ({resolved})"),
            _ => "Default".to_string(),
        },
        Some(m) => m.name,
        None => FALLBACK_MODELS.iter().find(|m| m.0 == saved).map_or_else(|| saved.to_string(), |m| m.1.to_string()),
    }
}

pub fn effort_name(id: &str) -> String {
    match id {
        "" => "Default".into(),
        "none" => "None".into(),
        "minimal" => "Minimal".into(),
        "low" => "Low".into(),
        "medium" => "Medium".into(),
        "high" => "High".into(),
        "xhigh" => "Max".into(),
        other => {
            let mut chars = other.chars();
            chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
        }
    }
}

pub fn fetch_models(cx: &mut Context<CodexPane>) {
    if MODELS_FETCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_spawn(async {
                let saved = app_server::saved_models();
                if saved.is_empty() { app_server::list_models() } else { Ok(saved) }
            })
            .await;
        match result {
            Ok(list) if !list.is_empty() => {
                if let Ok(mut known) = MODEL_LIST.lock() {
                    known.get_or_insert(list);
                }
            }
            Ok(_) => {}
            Err(e) => eprintln!("kynex: couldn't list Codex models: {e}"),
        }
        this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
}

pub fn reported(list: Vec<ModelInfo>, cx: &mut Context<CodexPane>) {
    if list.is_empty() || known().as_ref() == Some(&list) {
        return;
    }
    if let Ok(mut known) = MODEL_LIST.lock() {
        *known = Some(list.clone());
    }
    cx.background_spawn(async move {
        if let Err(e) = app_server::save_models(&list) {
            eprintln!("kynex: {e}");
        }
    })
    .detach();
}

fn pick(value: String, cx: &mut Context<CodexPane>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let pane = cx.entity().downgrade();
    move |_, _, cx| {
        cx.stop_propagation();
        pane.update(cx, |this, cx| {
            this.menu = None;
            this.set_model(if value == "default" { String::new() } else { value.clone() }, cx);
        })
        .ok();
    }
}

impl CodexPane {
    pub(super) fn active_model(&self) -> String {
        self.session_model().unwrap_or_else(|| self.folder_model())
    }

    pub(super) fn session_model(&self) -> Option<String> {
        self.session.own_model.clone()
    }

    pub(super) fn folder_model(&self) -> String {
        self.settings.codex_model.clone()
    }

    pub(super) fn active_model_name(&self) -> String {
        let m = self.active_model();
        let m = if m.is_empty() { self.folder_model() } else { m };
        model_label(&m)
    }

    pub(super) fn set_model(&mut self, id: String, cx: &mut Context<Self>) {
        if self.session_model().is_some() {
            self.set_session_model(Some(id), cx);
        } else {
            self.set_project_model(id, cx);
        }
        cx.notify();
    }

    pub(super) fn set_session_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        let folder = self.folder_model();
        self.session.own_model = model.clone();
        self.session.use_model(model.clone().unwrap_or(folder));
        cx.emit(CodexChatEvent::ModelPinned(model));
        cx.notify();
    }

    fn set_project_model(&mut self, model: String, cx: &mut Context<Self>) {
        if self.settings.codex_model != model {
            self.settings.codex_model = model.clone();
            let dir = self.session.settings_folder().to_path_buf();
            if let Err(e) = self.settings.save(&dir) {
                self.toast(Toast::error(e), cx);
            }
            cx.emit(CodexChatEvent::ProjectSettingsChanged(dir));
        }
        if self.session.own_model.is_none() {
            self.session.use_model(model);
        }
    }

    pub(super) fn set_effort(&mut self, id: String, cx: &mut Context<Self>) {
        if self.settings.codex_effort != id {
            self.settings.codex_effort = id.clone();
            self.session.set_effort(id);
            let dir = self.session.settings_folder().to_path_buf();
            if let Err(e) = self.settings.save(&dir) {
                self.toast(Toast::error(e), cx);
            }
            cx.emit(CodexChatEvent::ProjectSettingsChanged(dir));
            cx.notify();
        }
    }

    pub(super) fn toggle_fast(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.codex_fast;
        self.set_fast(next, cx);
    }

    pub(super) fn set_fast(&mut self, fast: bool, cx: &mut Context<Self>) {
        if self.settings.codex_fast != fast {
            self.settings.codex_fast = fast;
            self.session.set_fast(fast);
            let dir = self.session.settings_folder().to_path_buf();
            if let Err(e) = self.settings.save(&dir) {
                self.toast(Toast::error(e), cx);
            }
            cx.emit(CodexChatEvent::ProjectSettingsChanged(dir));
            cx.notify();
        }
    }

    pub(super) fn set_summary(&mut self, summary: String, cx: &mut Context<Self>) {
        if self.settings.codex_summary != summary {
            self.settings.codex_summary = summary.clone();
            self.session.set_summary(summary);
            let dir = self.session.settings_folder().to_path_buf();
            if let Err(e) = self.settings.save(&dir) {
                self.toast(Toast::error(e), cx);
            }
            cx.emit(CodexChatEvent::ProjectSettingsChanged(dir));
            cx.notify();
        }
    }

    pub(super) fn model_items(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let current = self.active_model();
        models()
            .into_iter()
            .enumerate()
            .map(|(n, m)| {
                let is_default = m.value == "default";
                let selected = if is_default { current.is_empty() } else { m.value == current };
                div()
                    .id(("codex-model", n))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover))
                    .when(selected, |d| d.bg(t.active))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().text_color(t.text).child(m.name))
                            .when(!m.description.is_empty(), |d| {
                                d.child(div().text_xs().text_color(t.text_muted).child(m.description))
                            }),
                    )
                    .when(selected, |d| d.child(icon(Icon::Check, t.text_muted)))
                    .on_click(pick(m.value, cx))
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn effort_items(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.settings.codex_effort.clone();
        let mut levels: Vec<String> = vec![String::new()];
        let allowed = current_model(&self.active_model()).map(|m| m.efforts).unwrap_or_default();
        if allowed.is_empty() {
            levels.extend(["low", "medium", "high", "xhigh"].into_iter().map(str::to_string));
        } else {
            levels.extend(allowed);
        }
        levels
            .into_iter()
            .enumerate()
            .map(|(n, id)| {
                let name = effort_name(&id);
                menu_item(("codex-effort", n), name, current == id, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.set_effort(id.clone(), cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }
}
