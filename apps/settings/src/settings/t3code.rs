//! T3 Code integration page in Settings: install/update from EvilBorsch/t3code
//! (`main`), pick the default harness (provider) and model, and configure
//! voice dictation & Dynamic Island triggers.

use denial_look::words::{fill, tr};
use denial_look_gpui::{Icon, island, say, solid};
use gpui::{Context, Div, SharedString, Task, div, prelude::*};
use serde_json::{Value, json};

use super::parts::{ROW_GAP, ROW_PAD, TILE};
use super::{Layer, Settings};
use crate::catalog::Section;
use crate::denial;
use crate::t3code::{self, ProviderInfo, Status};

#[derive(Default)]
pub(super) struct T3Code {
    pub(super) status: Status,
    pub(super) read: bool,
    pub(super) busy: bool,
    pub(super) notice: Option<String>,
    pub(super) error: Option<String>,
    reading: Option<Task<()>>,
}

impl Settings {
    pub(super) fn follow_t3code(&mut self, cx: &mut Context<Self>) {
        if !self.screen.is_page("t3code") && !matches!(self.screen, super::Screen::Home) {
            self.t3code.reading = None;
            return;
        }
        if self.t3code.read && !self.screen.is_page("t3code") {
            return;
        }
        self.refresh_t3code(cx);
    }

    pub(super) fn refresh_t3code(&mut self, cx: &mut Context<Self>) {
        let override_dir = self
            .kept("t3Code.installDir")
            .and_then(Value::as_str)
            .map(str::to_owned);
        self.t3code.reading = Some(cx.spawn(async move |this, cx| {
            let status = cx
                .background_spawn(async move { t3code::probe(override_dir.as_deref()) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.t3code.status = status;
                view.t3code.read = true;
                cx.notify();
            });
        }));
    }

    pub(super) fn t3code_summary(&self) -> Option<SharedString> {
        if !self.t3code.read {
            return None;
        }
        let s = &self.t3code.status;
        if !s.installed {
            return Some("T3 Code is not installed".into());
        }
        let version = s
            .commit
            .as_deref()
            .unwrap_or_else(|| tr("T3 Code is installed"));
        let label = if s.server_running {
            "{version} · running"
        } else {
            "{version} · stopped"
        };
        Some(fill(label, &[("version", version)]).into())
    }

    pub(super) fn t3code_page(
        &self,
        sections: &'static [Section],
        layer: Layer,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut parts = self.page(sections, layer, cx);
        let status = &self.t3code.status;

        // 1. Installation & updates island.
        parts.push(self.chip_row("Installation and updates"));
        let install_detail: SharedString = if status.installed {
            let commit = status.commit.as_deref().unwrap_or("main");
            let detail = if status.server_running {
                "EvilBorsch/t3code ({commit}) · the server runs (127.0.0.1:3773)"
            } else {
                "EvilBorsch/t3code ({commit}) · the server does not run"
            };
            fill(detail, &[("commit", commit)]).into()
        } else {
            "EvilBorsch/t3code (branch main) is not installed".into()
        };

        let mut install_card = island(&self.look).child(self.row(
            "t3code.status",
            Some(Icon::Code),
            if status.installed {
                "T3 Code is installed"
            } else {
                "T3 Code is not installed"
            },
            Some(install_detail),
            (true, false),
        ));

        let action_title: &'static str = if self.t3code.busy {
            "Downloading the T3 Code update…"
        } else if status.installed {
            "Update T3 Code from main"
        } else {
            "Install T3 Code from main"
        };
        let action_detail: SharedString = if let Some(err) = self.t3code.error.clone() {
            fill("Error: {why}", &[("why", &say(err))]).into()
        } else if let Some(msg) = &self.t3code.notice {
            msg.clone().into()
        } else if status.installed {
            "Checks the latest EvilBorsch/t3code release and installs the OTA update".into()
        } else {
            "Downloads the arm64 package of EvilBorsch/t3code and sets up OTA updates".into()
        };
        let action_row = self.row(
            "t3code.install-or-update",
            Some(Icon::Update),
            action_title,
            Some(action_detail),
            (false, !status.installed),
        );
        let action_row = self.live(
            action_row,
            layer.live() && !self.t3code.busy,
            cx,
            |this, _, cx| this.run_t3code_install_or_update(cx),
        );
        install_card = install_card
            .child(self.separator(0.))
            .child(action_row);

        if status.installed {
            let open_title = if status.restart_needed {
                "Restart T3 Code"
            } else {
                "Open T3 Code"
            };
            let open_detail: SharedString = if status.restart_needed {
                fill(
                    "v{running} runs now, v{installed} is installed",
                    &[
                        ("running", status.running_version.as_deref().unwrap_or("?")),
                        ("installed", status.active_version.as_deref().unwrap_or("?")),
                    ],
                )
                .into()
            } else {
                "Starts the T3 Code app and its server".into()
            };
            let open_row = self.row(
                "t3code.launch",
                Some(if status.restart_needed {
                    Icon::Update
                } else {
                    Icon::Apps
                }),
                open_title,
                Some(open_detail),
                (false, true),
            );
            let needs_restart = status.restart_needed;
            let open_row = self.live(open_row, layer.live(), cx, move |this, _, cx| {
                let dir = this
                    .kept("t3Code.installDir")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let result = if needs_restart {
                    t3code::restart(dir.as_deref())
                } else {
                    t3code::launch(dir.as_deref())
                };
                match result {
                    Ok(()) => {
                        this.t3code.notice = Some(if needs_restart {
                            "T3 Code restarts with the new update…".to_owned()
                        } else {
                            "T3 Code starts…".to_owned()
                        });
                        this.t3code.error = None;
                        this.refresh_t3code(cx);
                    }
                    Err(e) => {
                        this.t3code.error = Some(e);
                    }
                }
                cx.notify();
            });
            install_card = install_card
                .child(self.separator(0.))
                .child(open_row);
        }
        parts.push(install_card);

        // 2. Harness (provider instance) picker.
        let selected_instance = self
            .kept("t3Code.providerInstanceId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let selected_model = self
            .kept("t3Code.model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();

        let providers = &status.providers;
        parts.push(self.chip_row("Harness (agent provider)"));
        if providers.is_empty() {
            parts.push(
                island(&self.look).child(self.row(
                    "t3code.no-providers",
                    Some(Icon::Info),
                    "No providers found yet",
                    Some("Open T3 Code and sign in to at least one provider".into()),
                    (true, true),
                )),
            );
        } else {
            let mut card = island(&self.look);
            let total = providers.len();
            for (ix, provider) in providers.iter().enumerate() {
                if ix > 0 {
                    card = card.child(self.separator(0.));
                }
                let is_selected = (!selected_instance.is_empty()
                    && selected_instance == provider.instance_id)
                    || (selected_instance.is_empty() && ix == 0);
                let detail: SharedString = fill(
                    if provider.ready {
                        "Ready · models: {count}"
                    } else if provider.enabled {
                        "On · models: {count}"
                    } else {
                        "Off · models: {count}"
                    },
                    &[("count", &provider.models.len().to_string())],
                )
                .into();
                let mut row = self.row(
                    ("t3code-provider", ix),
                    None,
                    provider.display_name.clone(),
                    Some(detail),
                    (ix == 0, ix + 1 == total),
                );
                if is_selected {
                    row = row.child(
                        div()
                            .flex_none()
                            .text_color(solid(self.look.accent))
                            .child("✓"),
                    );
                }
                let inst_id = provider.instance_id.clone();
                let driver = provider.driver.clone();
                let default_model = provider
                    .models
                    .iter()
                    .find(|m| m.is_default)
                    .or_else(|| provider.models.first())
                    .map(|m| m.slug.clone())
                    .unwrap_or_default();
                let row = self.live(row, layer.live(), cx, move |this, _, cx| {
                    let inst = inst_id.clone();
                    let drv = driver.clone();
                    let mdl = default_model.clone();
                    this.change(
                        "Harness",
                        move |doc| {
                            denial::put(doc, "t3Code.providerInstanceId", json!(inst));
                            denial::put(doc, "t3Code.providerDriver", json!(drv));
                            denial::put(doc, "t3Code.model", json!(mdl));
                        },
                        cx,
                    );
                });
                card = card.child(row);
            }
            parts.push(card);
        }

        // 3. Model picker for the active harness.
        let active_provider: Option<&ProviderInfo> = providers
            .iter()
            .find(|p| p.instance_id == selected_instance)
            .or_else(|| providers.first());

        if let Some(provider) = active_provider
            && !provider.models.is_empty()
        {
            parts.push(self.chip_row("AI model"));
            let mut card = island(&self.look);
            let total = provider.models.len();
            for (ix, model) in provider.models.iter().enumerate() {
                if ix > 0 {
                    card = card.child(self.separator(0.));
                }
                let is_selected = (!selected_model.is_empty() && selected_model == model.slug)
                    || (selected_model.is_empty() && model.is_default);
                let mut row = self.row(
                    ("t3code-model", ix),
                    None,
                    model.name.clone(),
                    Some(model.slug.clone().into()),
                    (ix == 0, ix + 1 == total),
                );
                if is_selected {
                    row = row.child(
                        div()
                            .flex_none()
                            .text_color(solid(self.look.accent))
                            .child("✓"),
                    );
                }
                let slug = model.slug.clone();
                let inst = provider.instance_id.clone();
                let drv = provider.driver.clone();
                let row = self.live(row, layer.live(), cx, move |this, _, cx| {
                    let s = slug.clone();
                    let i = inst.clone();
                    let d = drv.clone();
                    this.change(
                        "AI model",
                        move |doc| {
                            denial::put(doc, "t3Code.providerInstanceId", json!(i));
                            denial::put(doc, "t3Code.providerDriver", json!(d));
                            denial::put(doc, "t3Code.model", json!(s));
                        },
                        cx,
                    );
                });
                card = card.child(row);
            }
            parts.push(card);
        }

        // 4. Voice & Workspace summary island.
        parts.push(self.chip_row("Voice and working folder"));
        let voice_detail: SharedString = if status.speech_installed {
            "GigaAM v4, offline: for the keyboard and the volume key".into()
        } else {
            "The package sber-whisper-asr is not installed".into()
        };
        parts.push(
            island(&self.look)
                .child(self.row(
                    "t3code.voice-model",
                    Some(Icon::Speaker),
                    "Speech recognition",
                    Some(voice_detail),
                    (true, false),
                ))
                .child(self.separator(0.))
                .child(self.row(
                    "t3code.workspace",
                    Some(Icon::Storage),
                    "Folder of the threads and their rights",
                    Some("~ (home folder) · full-access (bypass permissions)".into()),
                    (false, true),
                )),
        );

        let _ = (ROW_GAP, ROW_PAD, TILE);
        parts
    }

    fn run_t3code_install_or_update(&mut self, cx: &mut Context<Self>) {
        if self.t3code.busy {
            return;
        }
        let override_dir = self
            .kept("t3Code.installDir")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let repo_url = self
            .kept("t3Code.repoUrl")
            .and_then(Value::as_str)
            .unwrap_or(t3code::DEFAULT_REPO_URL)
            .to_owned();
        let branch = self
            .kept("t3Code.branch")
            .and_then(Value::as_str)
            .unwrap_or(t3code::DEFAULT_BRANCH)
            .to_owned();

        self.t3code.busy = true;
        self.t3code.error = None;
        self.t3code.notice = Some("Looking for an OTA update of EvilBorsch/t3code…".to_owned());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    t3code::install_or_update(override_dir.as_deref(), &repo_url, &branch)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.t3code.busy = false;
                match result {
                    Ok(version) => {
                        view.t3code.notice = Some(fill("Done ({version})", &[("version", &version)]));
                        view.t3code.error = None;
                        view.refresh_t3code(cx);
                    }
                    Err(err) => {
                        view.t3code.error = Some(err);
                        view.t3code.notice = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
