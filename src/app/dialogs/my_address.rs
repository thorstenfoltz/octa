//! **Help -> My IP address...**: the addresses a server sees this computer
//! at, for a database's or a bucket's firewall rule. Also opened by the
//! button beside Test connection in the database and cloud forms.
//!
//! The internet addresses are asked from an outside service
//! ([`octa::my_address::SERVICE`]) when the window opens or on **Ask
//! again**, never otherwise; each family on its own worker, so IPv4 shows
//! while IPv6 waits for its timeout. The local ones are read from the routing
//! table at once.

use std::sync::{Arc, Mutex};

use eframe::egui;

use octa::i18n::t;
use octa::my_address::{self, Family};
use octa::ui::settings::{
    DialogSize, center_on_first_show, dialog_header, remember_dialog_rect, size_dialog_window,
};

use super::super::state::OctaApp;

/// One internet answer: `None` while asked, then the address or the reason
/// there is none.
type Answer = Arc<Mutex<Option<Result<String, String>>>>;

pub(crate) struct MyAddressState {
    /// Internet IPv4, then IPv6.
    internet: [Answer; 2],
    /// This computer's IPv4, then IPv6.
    local: [Option<String>; 2],
}

const FAMILIES: [Family; 2] = [Family::V4, Family::V6];

impl OctaApp {
    /// Open the window (or ask again when it is open).
    pub(crate) fn open_my_address(&mut self, ctx: &egui::Context) {
        let internet: [Answer; 2] = Default::default();
        for (slot, family) in internet.iter().zip(FAMILIES) {
            let (slot, ctx) = (slot.clone(), ctx.clone());
            // ponytail: no LongTasks token, a 15 s lookup is not worth a
            // finish notification (exempt in long_task_tokens_tests).
            std::thread::spawn(move || {
                let answer = my_address::internet_address(family)
                    .map(|ip| ip.to_string())
                    .map_err(|e| format!("{e:#}"));
                if let Ok(mut s) = slot.lock() {
                    *s = Some(answer);
                }
                ctx.request_repaint();
            });
        }
        let local = FAMILIES.map(|f| my_address::local_address(f).map(|ip| ip.to_string()));
        self.my_address = Some(MyAddressState { internet, local });
    }
}

/// What a row shows: the address, still asking, none because this computer has
/// no such connection, or a failed lookup with the reason.
enum Shown {
    Address(String),
    Asking,
    None,
    Failed(String),
}

pub(crate) fn render_my_address_dialog(app: &mut OctaApp, ctx: &egui::Context) {
    let Some(state) = app.my_address.as_ref() else {
        return;
    };
    let internet: Vec<Shown> = state
        .internet
        .iter()
        .zip(&state.local)
        .map(
            |(slot, local)| match slot.lock().ok().and_then(|s| s.clone()) {
                None => Shown::Asking,
                Some(Ok(ip)) => Shown::Address(ip),
                // Without a way out over this family there was nothing to ask.
                Some(Err(_)) if local.is_none() => Shown::None,
                Some(Err(e)) => Shown::Failed(e),
            },
        )
        .collect();
    let local: Vec<Shown> = state
        .local
        .iter()
        .map(|ip| match ip {
            Some(ip) => Shown::Address(ip.clone()),
            None => Shown::None,
        })
        .collect();
    let asking = internet.iter().any(|s| matches!(s, Shown::Asking));

    let (mut close, mut ask_again) = (false, false);
    let dialog_id = egui::Id::new("octa_my_address_dialog");
    let size_key = dialog_id.with("octa_dlg_size");
    let mut size = ctx.data_mut(|d| d.get_temp::<DialogSize>(size_key).unwrap_or_default());
    let minimized = size == DialogSize::Minimized;
    let mut chrome_close = false;

    let center = center_on_first_show(ctx, egui::vec2(460.0, 330.0));
    let window = egui::Window::new("octa_my_address")
        .id(dialog_id)
        .title_bar(false)
        .collapsible(false);
    let window = size_dialog_window(ctx, dialog_id, size, window, |w| {
        w.resizable(true)
            .default_width(460.0)
            .default_height(330.0)
            .min_width(340.0)
            .min_height(200.0)
            .default_pos(center)
    });
    let inner = window.show(ctx, |ui| {
        if dialog_header(
            ui,
            "my_address_header",
            egui::RichText::new(t("my_address.title")),
            &mut size,
        ) {
            chrome_close = true;
        }
        if minimized {
            return;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.label(t("my_address.intro"));
            ui.add_space(8.0);
            let rows = [
                ("my_address.internet", "IPv4", &internet[0]),
                ("my_address.internet", "IPv6", &internet[1]),
                ("my_address.local", "IPv4", &local[0]),
                ("my_address.local", "IPv6", &local[1]),
            ];
            octa::ui::control_row::control_grid(ui, "my_address_grid", |ui| {
                for (key, family, shown) in rows {
                    ui.label(format!("{} {family}", t(key)))
                        .on_hover_text(t(&format!("{key}_hint")));
                    let address = match shown {
                        Shown::Address(ip) => {
                            ui.add(
                                egui::Label::new(egui::RichText::new(ip).monospace())
                                    .selectable(true),
                            );
                            Some(ip)
                        }
                        Shown::Asking => {
                            octa::ui::control_row::control_line(ui, |ui| {
                                ui.spinner();
                                ui.label(t("my_address.asking"));
                            });
                            None
                        }
                        Shown::None => {
                            ui.add(
                                egui::Label::new(egui::RichText::new(t("my_address.none")).weak())
                                    .selectable(true),
                            )
                            .on_hover_text(t("my_address.none_hint"));
                            None
                        }
                        Shown::Failed(why) => {
                            ui.colored_label(ui.visuals().warn_fg_color, t("my_address.failed"))
                                .on_hover_text(why);
                            None
                        }
                    };
                    let no_copy = match shown {
                        Shown::Asking => "my_address.asking",
                        Shown::Failed(_) => "my_address.failed",
                        _ => "my_address.none_hint",
                    };
                    let copy = ui
                        .add_enabled(address.is_some(), egui::Button::new(t("my_address.copy")))
                        .on_hover_text(t("my_address.copy_hint"))
                        .on_disabled_hover_text(t(no_copy));
                    if copy.clicked()
                        && let Some(ip) = address
                    {
                        ui.ctx().copy_text(ip.clone());
                    }
                    ui.end_row();
                }
            });
            for (_, family, shown) in rows {
                if let Shown::Failed(why) = shown {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(format!("{family}\n{why}"))
                            .selectable(true)
                            .wrap(),
                    );
                }
            }
            ui.add_space(8.0);
            ui.label(egui::RichText::new(t("my_address.note")).weak());
            ui.label(
                egui::RichText::new(
                    t("my_address.service_note").replace("{url}", my_address::SERVICE),
                )
                .weak(),
            );
            ui.add_space(8.0);
            octa::ui::control_row::control_line(ui, |ui| {
                if ui
                    .add_enabled(!asking, egui::Button::new(t("my_address.ask_again")))
                    .on_hover_text(t("my_address.ask_again_hint"))
                    .on_disabled_hover_text(t("my_address.asking"))
                    .clicked()
                {
                    ask_again = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("common.close")).clicked() {
                        close = true;
                    }
                });
            });
        });
    });
    if let Some(inner) = inner {
        remember_dialog_rect(ctx, dialog_id, size, inner.response.rect);
    }
    ctx.data_mut(|d| {
        d.insert_temp(
            size_key,
            if chrome_close {
                DialogSize::Normal
            } else {
                size
            },
        )
    });
    if close || chrome_close {
        app.my_address = None;
    } else if ask_again {
        app.open_my_address(ctx);
    }
}

#[cfg(test)]
#[path = "my_address_tests.rs"]
mod tests;
