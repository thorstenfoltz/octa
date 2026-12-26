//! Renderer for the sidebar cloud-storage browser. Pure UI: it reads the
//! connection list + cached listings + sign-in status and returns a
//! [`CloudTreeAction`] the caller dispatches to the background workers in
//! [`super::cloud_browser`] (interaction-struct pattern, same as
//! `ui::directory_tree`).

use std::collections::{HashMap, HashSet};

use eframe::egui;

use octa::cloud::{CloudConnection, CloudKind, ObjectEntry};
use octa::ui::status_bar::human_size;
use octa::ui::tree_filter::{self, RowFilter, TreeSearch};

use super::cloud_browser::{
    CloudHit, CloudSelection, CloudSort, ConnPrefix, ListState, SignInState, root_prefix,
    sorted_entries,
};
use super::sidebar_hidden;

const INDENT_PER_LEVEL: f32 = 14.0;

/// What the user did in the cloud tree this frame.
#[derive(Default)]
pub(crate) struct CloudTreeAction {
    /// **Hide** on a connection: its `sidebar_hidden` key.
    pub(crate) hide: Option<String>,
    /// **Show** in the Hidden section: the key to show again.
    pub(crate) show: Option<String>,
    /// **Add as library...**: the Settings library form, prefilled with
    /// `(name to suggest, connection id, key)`; a folder's key ends in `/`.
    pub(crate) add_library: Option<(String, String, String)>,
    /// Expand/collapse a node (connection root has prefix `""`).
    pub(crate) toggle: Option<ConnPrefix>,
    /// Open a file: (conn_id, key, name).
    pub(crate) open: Option<(String, String, String)>,
    /// Run sign-in for a connection.
    pub(crate) sign_in: Option<String>,
    /// Arm the "Sign out (clear saved keys)" confirm for a connection.
    pub(crate) sign_out_arm: Option<String>,
    /// Confirmed sign-out: clear this connection's saved secret.
    pub(crate) sign_out_yes: Option<String>,
    /// Cancel an armed sign-out confirm.
    pub(crate) sign_out_cancel: bool,
    /// Refresh a connection's listings.
    pub(crate) refresh: Option<String>,
    /// Change the file sort order.
    pub(crate) set_sort: Option<CloudSort>,
    /// Hide the cloud section.
    pub(crate) close: bool,
    /// User clicked "+ Add connection": open Settings at the Cloud section
    /// with an empty connection form.
    pub(crate) add_connection: bool,
    /// Ctrl-clicked a file: toggle it in the batch selection (do not open it).
    pub(crate) toggle_select: Option<CloudSelection>,
    /// Union every selected object (downloads them, then opens the Union dialog).
    pub(crate) union_selected: bool,
    /// "List contents as table...": recursively inventory (conn_id, prefix)
    /// into a detached tab.
    pub(crate) inventory: Option<(String, String)>,
    /// "Earlier versions...": (conn_id, file key).
    pub(crate) versions: Option<(String, String)>,
    /// "Load into database...": (conn_id, file key).
    pub(crate) load_into_db: Option<(String, String)>,
    /// "Save the active tab here...": (conn_id, folder key).
    pub(crate) save_here: Option<(String, String)>,
    /// "Add to folder comparison...": (conn_id, folder key).
    pub(crate) compare_folder: Option<(String, String)>,
    /// Drop the batch selection.
    pub(crate) clear_selection: bool,
    /// Copy / move / delete cloud objects: the targets plus the operation.
    /// Carries the whole batch selection when the right-clicked row is part of
    /// one, so the menu acts on what is highlighted rather than only on the row
    /// under the pointer. A key ending in `/` is a folder (always on its own,
    /// since folders are never part of the selection) and is recursive.
    pub(crate) object_op: Option<(Vec<CloudSelection>, CloudObjOp)>,
    /// "Union tables in this folder...": (conn_id, prefix, recursive). Lists
    /// the folder, downloads every readable table, opens the Union dialog.
    pub(crate) union_folder: Option<(String, String, bool)>,
    /// Replace the whole batch selection (rubber-band marquee result).
    pub(crate) set_selection: Option<HashSet<CloudSelection>>,
    /// Search every object under the expanded connections for the query.
    pub(crate) search_all: bool,
    /// Stop the running search.
    pub(crate) cancel_search: bool,
    /// A folder search hit was clicked: expand the tree down to
    /// (conn_id, folder key).
    pub(crate) reveal: Option<ConnPrefix>,
}

/// Shared, read-only borrows the caller assembles and threads through the
/// connection/listing renderers (bundled so the draw functions - and this
/// entry point - stay under the argument limit). `listings`/`sign_in` are
/// snapshots taken under their mutex; `cli_avail`/`secret_present` are the
/// memoised per-connection lookups (the caller does the IO, never the paint).
pub(crate) struct TreeCtx<'a> {
    pub(crate) listings: &'a HashMap<ConnPrefix, ListState>,
    pub(crate) expanded: &'a HashSet<ConnPrefix>,
    pub(crate) sign_in: &'a HashMap<String, SignInState>,
    pub(crate) cli_avail: &'a HashMap<CloudKind, bool>,
    pub(crate) secret_present: &'a HashMap<String, bool>,
    /// Connection id with an armed "Sign out" confirm, if any.
    pub(crate) sign_out_confirm: Option<&'a str>,
    /// Current file sort order.
    pub(crate) sort: CloudSort,
    /// Objects Ctrl-clicked for a batch action (Union).
    pub(crate) selected: &'a HashSet<CloudSelection>,
    /// The deep search's results.
    pub(crate) search: &'a TreeSearch<CloudHit>,
    /// The active tab holds something to upload.
    pub(crate) can_upload: bool,
    /// A database connection allows writes, for **Load into database...**.
    pub(crate) can_load: bool,
}

/// The listing node being drawn, and the filter that still applies there.
#[derive(Clone, Copy)]
struct Node<'a, 'f> {
    conn_id: &'a str,
    /// The connection's kind, for the entries a read-only kind greys.
    kind: CloudKind,
    prefix: &'a str,
    depth: usize,
    filter: Option<&'f str>,
}

/// Where a file row sits, for the rubber band: its rectangle, connection and
/// object. References, so a row that is not drawn costs no allocation.
type RowSpot<'a> = (egui::Rect, &'a str, &'a ObjectEntry);

/// The height one tree row takes, gap below it included: a `horizontal` row
/// is at least `interact_size` tall and grows to the text.
fn row_pitch(ui: &egui::Ui) -> f32 {
    ui.spacing()
        .interact_size
        .y
        .max(ui.text_style_height(&egui::TextStyle::Body))
        + ui.spacing().item_spacing.y
}

/// Leave the room of `skipped` rows that were not drawn. They take exactly
/// what drawn rows take, so the scroll bar and the rows below stay put.
fn skip_rows(ui: &mut egui::Ui, skipped: &mut usize, pitch: f32) {
    if *skipped > 0 {
        let height = *skipped as f32 * pitch - ui.spacing().item_spacing.y;
        ui.allocate_space(egui::vec2(0.0, height));
        *skipped = 0;
    }
}

/// Render the cloud section. The list fills the height it is given; a shared
/// panel gives each browser its own part (`sidebar::stacked_section`).
pub(crate) fn render_cloud_tree<'a>(
    ui: &mut egui::Ui,
    connections: &'a [CloudConnection],
    hidden: &[(String, String)],
    ctx: &TreeCtx<'a>,
    query: &mut String,
) -> CloudTreeAction {
    let mut action = CloudTreeAction::default();
    ui.horizontal(|ui| {
        // The header label has to match the buttons beside it in *box* size, not
        // just font size: a bare `Label` allocates only its text, while a Button
        // adds `button_padding` around it, so the label came out visibly smaller
        // however the text was styled. Giving it the same padding (and the same
        // Button text style, unbolded) makes all four controls one uniform row.
        egui::Frame::NONE
            .inner_margin(ui.style().spacing.button_padding)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(octa::i18n::t("cloud.connections"))
                        .text_style(egui::TextStyle::Button),
                );
            });
        // All three controls are plain `Button`s of the same text size, so they
        // line up as one row. `small_button` shrinks the padding and a
        // `menu_button` cannot be small at all, so mixing them (as this header
        // used to) gives every control a different height.
        if ui
            .button(octa::i18n::t("cloud.add_connection_btn"))
            .on_hover_text(octa::i18n::t("cloud.add_connection_btn_hint"))
            .clicked()
        {
            // Sits in the header, above the `connections.is_empty()` early
            // return below, so it is reachable precisely when there is nothing
            // to browse yet and the user needs their first connection.
            action.add_connection = true;
        }
        draw_sort_menu(ui, ctx.sort, &mut action);
        // Close sits last, hard right, away from the two it is easy to misclick.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("×")
                .on_hover_text(octa::i18n::t("cloud.close_hint"))
                .clicked()
            {
                action.close = true;
            }
        });
    });

    // Selection bar, present only while objects are Ctrl-clicked. Mirrors the
    // directory tree: a context menu alone is too easy to miss, and the count
    // is worth seeing while a selection is being built.
    if !ctx.selected.is_empty() {
        let count = ctx.selected.len();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{count} {}",
                    octa::i18n::t("union_tree.n_selected")
                ))
                .size(11.0),
            );
            if ui
                .add_enabled(
                    count >= 2,
                    egui::Button::new(octa::i18n::t("union_tree.union_btn")).small(),
                )
                .on_hover_text(octa::i18n::t("cloud.union_hint"))
                .clicked()
            {
                action.union_selected = true;
            }
            if ui
                .small_button("×")
                .on_hover_text(octa::i18n::t("union_tree.clear"))
                .clicked()
            {
                action.clear_selection = true;
            }
        });
    }

    if connections.is_empty() {
        if hidden.is_empty() {
            ui.label(
                egui::RichText::new(octa::i18n::t("cloud.connect_hint"))
                    .size(11.0)
                    .color(ui.visuals().weak_text_color()),
            );
        } else {
            action.show = sidebar_hidden::hidden_section(ui, "cloud_tree", hidden);
        }
        return action;
    }

    action.search_all = tree_filter::search_box(ui, "cloud_tree_search", query).search_all;
    let mut hit_action = CloudTreeAction::default();
    action.cancel_search =
        tree_filter::search_results(ui, "cloud_tree_search_results", ctx.search, |ui, hit| {
            draw_hit(ui, hit, &mut hit_action);
        });
    action.open = hit_action.open;
    let needle = tree_filter::needle(query);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .id_salt("cloud_tree_scroll")
        .show(ui, |ui| {
            // Truncate long names/keys to the panel width instead of letting
            // them force the panel wider than the widest filename (which would
            // block the user from dragging the divider narrower). Full names
            // stay reachable via the per-row hover tooltips.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);

            // The visible strip of the list: what a drag has to start inside,
            // and what the auto-scroll measures its edges from.
            let viewport = ui.clip_rect();

            let mut rows: Vec<RowSpot<'_>> = Vec::new();
            for conn in connections {
                draw_connection(ui, ctx, conn, needle.as_deref(), &mut action, &mut rows);
            }

            action.show = sidebar_hidden::hidden_section(ui, "cloud_tree", hidden);
            cloud_marquee(ui, ctx, viewport, &rows, &mut action);
            delete_key_shortcut(ui, ctx, &mut action);
        });
    action
}

/// A compact "Sort" menu: pick how files are ordered in every folder.
fn draw_sort_menu(ui: &mut egui::Ui, current: CloudSort, action: &mut CloudTreeAction) {
    ui.menu_button(octa::i18n::t("cloud.sort"), |ui| {
        for (opt, key) in [
            (CloudSort::NameAsc, "cloud.sort_name_asc"),
            (CloudSort::NameDesc, "cloud.sort_name_desc"),
            (CloudSort::ModifiedNewest, "cloud.sort_newest"),
            (CloudSort::ModifiedOldest, "cloud.sort_oldest"),
            (CloudSort::SizeLargest, "cloud.sort_largest"),
            (CloudSort::SizeSmallest, "cloud.sort_smallest"),
        ] {
            if ui
                .selectable_label(current == opt, octa::i18n::t(key))
                .clicked()
            {
                action.set_sort = Some(opt);
                ui.close();
            }
        }
    })
    .response
    .on_hover_text(octa::i18n::t("cloud.sort_hint"));
}

/// Delete / Backspace on a selection asks to delete it, opening the same
/// confirmation dialog the context menu's **Delete** does. Never deletes
/// outright: the operation is irreversible without bucket versioning, so a
/// keypress must not be the last word.
///
/// `Delete` is the physical key, so this is the `Entf` key on a German layout
/// and every other layout's equivalent, with no per-layout handling. Backspace
/// is accepted too because Mac laptop keyboards have no forward-delete.
///
/// Two guards keep it from firing while the user means something else:
/// nothing may hold keyboard focus (a search box, the SQL editor, a cell being
/// edited), and the pointer has to be over the cloud list, so a selection left
/// behind in the sidebar cannot be deleted by a Delete meant for the table.
fn delete_key_shortcut(ui: &egui::Ui, ctx: &TreeCtx, action: &mut CloudTreeAction) {
    if ctx.selected.is_empty() || !ui.ui_contains_pointer() {
        return;
    }
    if ui.ctx().memory(|m| m.focused()).is_some() {
        return;
    }
    let pressed =
        ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace));
    if pressed {
        action.object_op = Some((ctx.selected.iter().cloned().collect(), CloudObjOp::Delete));
    }
}

/// Selection the band started from, remembered for the life of one drag so a
/// Ctrl-drag adds to it rather than to itself.
#[derive(Clone)]
struct CloudMarqueeBase(HashSet<CloudSelection>);

/// One frame of the cloud-tree rubber-band. The geometry, the click-vs-drag
/// threshold and the edge auto-scroll all live in the shared
/// [`crate::ui::directory_tree::drive_marquee`], so this tree and the local
/// file tree behave identically; only the selection type differs.
fn cloud_marquee(
    ui: &egui::Ui,
    ctx: &TreeCtx,
    viewport: egui::Rect,
    rows: &[RowSpot<'_>],
    action: &mut CloudTreeAction,
) {
    use crate::ui::directory_tree::drive_marquee;

    let mem_id = egui::Id::new("cloud_marquee_state");
    let base_id = egui::Id::new("cloud_marquee_base");
    let mut ctrl = false;
    let Some(frame) = drive_marquee(ui, mem_id, viewport, &mut ctrl) else {
        ui.memory_mut(|m| m.data.remove::<CloudMarqueeBase>(base_id));
        return;
    };

    // Capture the pre-drag selection once, on the frame the band appears.
    let base = ui
        .memory(|m| m.data.get_temp::<CloudMarqueeBase>(base_id))
        .unwrap_or_else(|| {
            let b = CloudMarqueeBase(if ctrl {
                ctx.selected.clone()
            } else {
                HashSet::new()
            });
            ui.memory_mut(|m| m.data.insert_temp(base_id, b.clone()));
            b
        });

    let centers: Vec<f32> = rows.iter().map(|(r, _, _)| r.center().y).collect();
    let mut selected = base.0;
    for i in frame.contains_row(&centers) {
        let (_, conn_id, entry) = rows[i];
        selected.insert(CloudSelection {
            conn_id: conn_id.to_string(),
            key: entry.key.clone(),
            name: entry.name.clone(),
        });
    }
    action.set_selection = Some(selected);

    let band = frame.band_rect(viewport.x_range());
    let fill = ui.visuals().selection.bg_fill.linear_multiply(0.25);
    ui.painter().rect_filled(band, 2.0, fill);
    ui.painter().rect_stroke(
        band,
        2.0,
        egui::Stroke::new(1.0_f32, ui.visuals().selection.stroke.color),
        egui::StrokeKind::Inside,
    );
}

/// One deep-search hit: the object or folder, and the folder it sits in.
fn draw_hit(ui: &mut egui::Ui, hit: &CloudHit, action: &mut CloudTreeAction) {
    let folder = hit
        .key
        .trim_end_matches('/')
        .rsplit_once('/')
        .map(|(f, _)| f)
        .unwrap_or("");
    let place = format!("{} / {folder}", hit.conn_name);
    let label = if hit.is_folder {
        format!("{}/", hit.name)
    } else {
        hit.name.clone()
    };
    let hint = if hit.is_folder {
        "treesearch.folder_result_hint"
    } else {
        "treesearch.result_hint"
    };
    let resp = ui
        .horizontal(|ui| {
            let resp = ui
                .add(egui::Label::new(label).sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{}\n{}", hit.key, octa::i18n::t(hint)));
            ui.label(
                egui::RichText::new(&place)
                    .small()
                    .color(ui.visuals().weak_text_color()),
            );
            resp
        })
        .inner;
    if resp.clicked() && hit.is_folder {
        action.reveal = Some((hit.conn_id.clone(), hit.key.clone()));
    } else if resp.clicked() {
        action.open = Some((hit.conn_id.clone(), hit.key.clone(), hit.name.clone()));
    }
}

/// Whether anything already listed under `prefix` matches `needle`.
fn subtree_matches(
    listings: &HashMap<ConnPrefix, ListState>,
    conn_id: &str,
    prefix: &str,
    needle: &str,
) -> bool {
    match listings.get(&(conn_id.to_string(), prefix.to_string())) {
        Some(ListState::Ready(entries)) => entries.iter().any(|e| {
            tree_filter::matches(&e.name, needle)
                || (e.is_prefix && subtree_matches(listings, conn_id, &e.key, needle))
        }),
        Some(ListState::Loading) | Some(ListState::Error(_)) | None => false,
    }
}

fn draw_connection<'a>(
    ui: &mut egui::Ui,
    ctx: &TreeCtx<'a>,
    conn: &'a CloudConnection,
    filter: Option<&str>,
    action: &mut CloudTreeAction,
    rows: &mut Vec<RowSpot<'a>>,
) {
    let root = root_prefix(conn);
    let root_key = (conn.id.clone(), root.clone());
    // Connections always stay listed: they are where a search starts. A
    // match below one opens it.
    let row = RowFilter::of(filter, &conn.name, |n| {
        subtree_matches(ctx.listings, &conn.id, &root, n)
    });
    let is_open = ctx.expanded.contains(&root_key) || row == RowFilter::OpenForMatch;
    let has_cli = ctx.cli_avail.get(&conn.kind).copied().unwrap_or(false);
    let has_secret = ctx.secret_present.get(&conn.id).copied().unwrap_or(false);
    let sign_out_armed = ctx.sign_out_confirm == Some(conn.id.as_str());
    ui.horizontal(|ui| {
        let caret = if is_open { "▼" } else { "▶" };
        let resp = ui
            .add(
                egui::Label::new(format!("{caret} {} ({})", conn.name, kind_short(conn.kind)))
                    .sense(egui::Sense::click()),
            )
            .on_hover_text(format!("{}://{}", conn.kind.scheme(), conn.bucket))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            action.toggle = Some(root_key.clone());
        }
        resp.context_menu(|ui| {
            if ui
                .button(octa::i18n::t("inventory.list_contents"))
                .on_hover_text(octa::i18n::t("inventory.list_contents_hint"))
                .clicked()
            {
                action.inventory = Some((conn.id.clone(), root.clone()));
                ui.close();
            }
            // An account-level root is no folder yet: its children are buckets.
            if octa::ui::menu_entry::menu_entry(
                ui,
                &octa::i18n::t("folder_compare.add"),
                &octa::i18n::t("folder_compare.add_hint"),
                conn.account_level
                    .then(|| octa::i18n::t("greyed.need_folder_root"))
                    .as_deref(),
            ) {
                action.compare_folder = Some((conn.id.clone(), root.clone()));
                ui.close();
            }
            if !conn.account_level && ctx.can_upload {
                save_here_entry(ui, action, &conn.id, &root, conn.kind);
            }
            add_library_entry(ui, action, &conn.name, &conn.id, &root);
            ui.separator();
            if ui
                .button(octa::i18n::t("union_tree.union_folder"))
                .on_hover_text(octa::i18n::t("union_tree.union_folder_hint"))
                .clicked()
            {
                action.union_folder = Some((conn.id.clone(), root.clone(), false));
                ui.close();
            }
            if ui
                .button(octa::i18n::t("union_tree.union_folder_recursive"))
                .on_hover_text(octa::i18n::t("union_tree.union_folder_hint"))
                .clicked()
            {
                action.union_folder = Some((conn.id.clone(), root.clone(), true));
                ui.close();
            }
            ui.separator();
            if sidebar_hidden::hide_entry(ui) {
                action.hide = Some(sidebar_hidden::key(sidebar_hidden::Kind::Cloud, &conn.id));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Refresh (only meaningful once expanded).
            let refresh = ui
                .add_enabled(
                    is_open,
                    egui::Button::new(octa::i18n::t("cloud.refresh")).small(),
                )
                .on_hover_text(octa::i18n::t("cloud.refresh_hint"))
                .on_disabled_hover_text(octa::ui::menu_entry::disabled_tip(
                    &octa::i18n::t("cloud.refresh_hint"),
                    &octa::i18n::t("greyed.need_conn_open"),
                ));
            if refresh.clicked() {
                action.refresh = Some(conn.id.clone());
            }
            // Right-side control reflects how the connection authenticates:
            // public -> nothing to do; saved keys -> Sign out; otherwise the
            // browser Sign in (or a "needs CLI" note).
            if conn.anonymous {
                // nothing: the mode shows on the status line below.
            } else if has_secret {
                if ui
                    .add(egui::Button::new(octa::i18n::t("cloud.sign_out")).small())
                    .on_hover_text(octa::i18n::t("cloud.sign_out_hint"))
                    .clicked()
                {
                    action.sign_out_arm = Some(conn.id.clone());
                }
            } else if conn.kind.is_file_server() {
                // SFTP / WebDAV sign in with what the connection form holds
                // (agent, key file, saved password); there is no browser step.
            } else {
                match ctx.sign_in.get(&conn.id) {
                    Some(SignInState::InProgress) => {
                        ui.add(egui::Spinner::new().size(12.0));
                        ui.label(octa::i18n::t("cloud.signing_in"));
                    }
                    _ if has_cli => {
                        if ui
                            .add(egui::Button::new(octa::i18n::t("cloud.sign_in")).small())
                            .on_hover_text(octa::i18n::t("cloud.sign_in_hint"))
                            .clicked()
                        {
                            action.sign_in = Some(conn.id.clone());
                        }
                    }
                    // CLI missing: show the reason inline (visible without
                    // hovering), with the full explanation on hover.
                    _ => {
                        ui.label(
                            egui::RichText::new(octa::i18n::t("cloud.sign_in_no_cli"))
                                .small()
                                .color(ui.visuals().warn_fg_color),
                        )
                        .on_hover_text(octa::i18n::t("cloud.sign_in_needs_cli"));
                    }
                }
            }
        });
    });

    // Status line: auth mode + reachability from the last listing.
    draw_status_line(ui, ctx, conn, has_secret);

    // Sign-out confirm (clearing saved keys is destructive, so require a
    // second explicit click - mirrors the Settings Clear-secret guard).
    if sign_out_armed {
        ui.horizontal(|ui| {
            ui.add_space(INDENT_PER_LEVEL);
            ui.label(
                egui::RichText::new(octa::i18n::t("cloud.secret_clear_confirm"))
                    .small()
                    .color(ui.visuals().warn_fg_color),
            );
            if ui
                .small_button(octa::i18n::t("cloud.secret_clear_yes"))
                .clicked()
            {
                action.sign_out_yes = Some(conn.id.clone());
            }
            if ui
                .small_button(octa::i18n::t("cloud.secret_clear_cancel"))
                .clicked()
            {
                action.sign_out_cancel = true;
            }
        });
    }

    // Sign-in failure note under the row.
    if let Some(SignInState::Failed(msg)) = ctx.sign_in.get(&conn.id) {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("{} {msg}", octa::i18n::t("cloud.sign_in_failed")),
        );
    }

    if is_open {
        let node = Node {
            conn_id: &conn.id,
            kind: conn.kind,
            // `root_prefix`'s text, borrowed for as long as the rows are.
            prefix: conn.prefix.as_deref().unwrap_or_default(),
            depth: 1,
            filter: row.child_filter(filter),
        };
        draw_listing(ui, ctx, node, action, rows);
    }
}

/// Small second line: how the connection authenticates, plus whether the last
/// listing reached the bucket. No network here - reachability is read from the
/// cached root listing (so it persists when the node is collapsed).
fn draw_status_line(ui: &mut egui::Ui, ctx: &TreeCtx, conn: &CloudConnection, has_secret: bool) {
    let mode = if conn.anonymous {
        octa::i18n::t("cloud.mode_public")
    } else if has_secret {
        octa::i18n::t("cloud.mode_keys")
    } else if conn.kind == CloudKind::Sftp {
        octa::i18n::t("cloud.mode_agent_or_key")
    } else if conn.kind == CloudKind::WebDav {
        octa::i18n::t("cloud.mode_no_password")
    } else if conn.kind == CloudKind::HuggingFace {
        // No token: the dataset is read as anyone may read it.
        octa::i18n::t("cloud.mode_public")
    } else {
        octa::i18n::t("cloud.mode_signin")
    };
    ui.horizontal(|ui| {
        ui.add_space(INDENT_PER_LEVEL);
        ui.label(
            egui::RichText::new(mode)
                .small()
                .color(ui.visuals().weak_text_color()),
        );
        match ctx.listings.get(&(conn.id.clone(), root_prefix(conn))) {
            Some(ListState::Ready(_)) => {
                ui.label(
                    egui::RichText::new(octa::i18n::t("cloud.reachable"))
                        .small()
                        .color(egui::Color32::from_rgb(0x4c, 0xaf, 0x50)),
                );
            }
            Some(ListState::Error(_)) => {
                ui.label(
                    egui::RichText::new(octa::i18n::t("cloud.unreachable"))
                        .small()
                        .color(ui.visuals().error_fg_color),
                );
            }
            _ => {}
        }
    });
}

/// Render the cached listing for one node, recursing into expanded folders.
///
/// Only the rows in view are drawn. A row off screen that is a file or a
/// closed folder is passed over by its height ([`skip_rows`]): building and
/// laying out every row of a folder of thousands of objects on every frame
/// made the whole window slow (~40 us a row in a debug build, measured
/// 2026-11-17). Its rectangle still goes to `rows`, so the rubber band can
/// select it while it scrolls past.
fn draw_listing<'a>(
    ui: &mut egui::Ui,
    ctx: &TreeCtx<'a>,
    node: Node<'a, '_>,
    action: &mut CloudTreeAction,
    rows: &mut Vec<RowSpot<'a>>,
) {
    let Node {
        conn_id,
        kind,
        prefix,
        depth,
        filter,
    } = node;
    let indent = depth as f32 * INDENT_PER_LEVEL;
    match ctx.listings.get(&(conn_id.to_string(), prefix.to_string())) {
        None | Some(ListState::Loading) => {
            indented(ui, indent, |ui| {
                ui.add(egui::Spinner::new().size(12.0));
                ui.label(octa::i18n::t("cloud.loading"));
            });
        }
        Some(ListState::Error(msg)) => {
            indented(ui, indent, |ui| {
                octa::ui::message::selectable_message(ui, ui.visuals().error_fg_color, msg);
            });
        }
        Some(ListState::Ready(entries)) => {
            if entries.is_empty() {
                indented(ui, indent, |ui| {
                    ui.label(
                        egui::RichText::new(octa::i18n::t("cloud.empty"))
                            .color(ui.visuals().weak_text_color()),
                    );
                });
                return;
            }
            let pitch = row_pitch(ui);
            // The folders open under this connection, so a row can ask
            // without building a key of its own.
            let open_here: HashSet<&str> = ctx
                .expanded
                .iter()
                .filter(|(c, _)| c == conn_id)
                .map(|(_, p)| p.as_str())
                .collect();
            let mut skipped = 0usize;
            // Where the next row would start, and whether it is in view.
            let next_row = |ui: &egui::Ui, skipped: usize| {
                let top = ui.cursor().top() + skipped as f32 * pitch;
                let spot = egui::Rect::from_min_size(
                    egui::pos2(ui.max_rect().left(), top),
                    egui::vec2(ui.available_width(), pitch - ui.spacing().item_spacing.y),
                );
                (spot, ui.is_rect_visible(spot))
            };
            // ponytail: the folder is sorted on every frame (200,000 objects:
            // 74 ms a frame in a debug build, most of it this); keep the order
            // with the listing if folders that big turn up.
            for entry in sorted_entries(entries, ctx.sort) {
                if entry.is_prefix {
                    let row = RowFilter::of(filter, &entry.name, |n| {
                        subtree_matches(ctx.listings, conn_id, &entry.key, n)
                    });
                    if row == RowFilter::Hide {
                        continue;
                    }
                    let is_open =
                        open_here.contains(entry.key.as_str()) || row == RowFilter::OpenForMatch;
                    if !is_open && !next_row(ui, skipped).1 {
                        skipped += 1;
                        continue;
                    }
                    skip_rows(ui, &mut skipped, pitch);
                    let key = (conn_id.to_string(), entry.key.clone());
                    let caret = if is_open { "▼" } else { "▶" };
                    let resp = indented(ui, indent, |ui| {
                        ui.add(
                            egui::Label::new(format!("{caret} {}", entry.name))
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                    });
                    if resp.clicked() {
                        action.toggle = Some(key.clone());
                    }
                    resp.context_menu(|ui| {
                        if ui
                            .button(octa::i18n::t("inventory.list_contents"))
                            .on_hover_text(octa::i18n::t("inventory.list_contents_hint"))
                            .clicked()
                        {
                            action.inventory = Some((conn_id.to_string(), entry.key.clone()));
                            ui.close();
                        }
                        if ui
                            .button(octa::i18n::t("folder_compare.add"))
                            .on_hover_text(octa::i18n::t("folder_compare.add_hint"))
                            .clicked()
                        {
                            action.compare_folder = Some((conn_id.to_string(), entry.key.clone()));
                            ui.close();
                        }
                        if ctx.can_upload {
                            save_here_entry(ui, action, conn_id, &entry.key, kind);
                        }
                        add_library_entry(ui, action, &entry.name, conn_id, &entry.key);
                        ui.separator();
                        if ui
                            .button(octa::i18n::t("union_tree.union_folder"))
                            .on_hover_text(octa::i18n::t("union_tree.union_folder_hint"))
                            .clicked()
                        {
                            action.union_folder =
                                Some((conn_id.to_string(), entry.key.clone(), false));
                            ui.close();
                        }
                        if ui
                            .button(octa::i18n::t("union_tree.union_folder_recursive"))
                            .on_hover_text(octa::i18n::t("union_tree.union_folder_hint"))
                            .clicked()
                        {
                            action.union_folder =
                                Some((conn_id.to_string(), entry.key.clone(), true));
                            ui.close();
                        }
                        object_op_menu(
                            ui,
                            vec![CloudSelection {
                                conn_id: conn_id.to_string(),
                                key: entry.key.clone(),
                                name: entry.name.clone(),
                            }],
                            action,
                            kind,
                        );
                    });
                    if is_open {
                        let child = Node {
                            prefix: &entry.key,
                            depth: depth + 1,
                            filter: row.child_filter(filter),
                            ..node
                        };
                        draw_listing(ui, ctx, child, action, rows);
                    }
                } else {
                    if filter.is_some_and(|n| !tree_filter::matches(&entry.name, n)) {
                        continue;
                    }
                    let (spot, in_view) = next_row(ui, skipped);
                    if !in_view {
                        rows.push((spot, conn_id, entry));
                        skipped += 1;
                        continue;
                    }
                    skip_rows(ui, &mut skipped, pitch);
                    // Compact inline metadata (size + full last-modified
                    // timestamp); the hover tooltip carries the full key and
                    // exact byte count. Object stores expose only a
                    // last-modified time, not a separate creation time.
                    let meta = format_entry_meta(entry.size, entry.modified.as_ref());
                    let label = format!("{}{}", entry.name, meta);
                    let mut tip = entry.key.clone();
                    if let Some(sz) = entry.size {
                        tip.push_str(&format!(
                            "\n{} {} ({} bytes)",
                            octa::i18n::t("cloud.size"),
                            human_size(sz),
                            sz
                        ));
                    }
                    if let Some(m) = entry.modified.as_ref() {
                        tip.push_str(&format!(
                            "\n{} {} UTC",
                            octa::i18n::t("cloud.modified"),
                            m.format("%Y-%m-%d %H:%M:%S")
                        ));
                    }
                    let sel = CloudSelection {
                        conn_id: conn_id.to_string(),
                        key: entry.key.clone(),
                        name: entry.name.clone(),
                    };
                    let is_selected = ctx.selected.contains(&sel);
                    let resp = indented(ui, indent, |ui| {
                        let text = if is_selected {
                            // Selected rows are tinted, matching the local tree.
                            egui::RichText::new(label)
                                .background_color(ui.visuals().selection.bg_fill)
                        } else {
                            egui::RichText::new(label)
                        };
                        ui.add(egui::Label::new(text).sense(egui::Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(tip)
                    });
                    rows.push((resp.rect, conn_id, entry));
                    if resp.clicked() {
                        let mods = ui.input(|i| i.modifiers);
                        if mods.ctrl || mods.command {
                            // Ctrl-click builds a batch selection to Union; it
                            // must not also open the file.
                            action.toggle_select = Some(sel.clone());
                        } else {
                            action.open =
                                Some((conn_id.to_string(), entry.key.clone(), entry.name.clone()));
                        }
                    }
                    // Union via right-click, mirroring the directory tree:
                    // offered on a row that is part of a 2+ selection, a
                    // disabled how-to hint otherwise.
                    let count = ctx.selected.len();
                    resp.context_menu(|ui| {
                        if is_selected && count >= 2 {
                            if ui
                                .button(format!(
                                    "{} ({count})",
                                    octa::i18n::t("union_tree.selected")
                                ))
                                .on_hover_text(octa::i18n::t("cloud.union_hint"))
                                .clicked()
                            {
                                action.union_selected = true;
                                ui.close();
                            }
                        } else {
                            ui.add_enabled(
                                false,
                                egui::Button::new(octa::i18n::t("union_tree.need_two")),
                            );
                        }
                        if octa::ui::menu_entry::menu_entry(
                            ui,
                            &octa::i18n::t("union_tree.clear"),
                            "",
                            (count == 0)
                                .then(|| octa::i18n::t("greyed.need_file_selection"))
                                .as_deref(),
                        ) {
                            action.clear_selection = true;
                            ui.close();
                        }
                        // Act on the highlighted batch when this row is in it;
                        // right-clicking an unselected row is still about that
                        // row alone.
                        let targets: Vec<CloudSelection> = if is_selected && count >= 2 {
                            ctx.selected.iter().cloned().collect()
                        } else {
                            vec![sel.clone()]
                        };
                        object_op_menu(ui, targets, action, kind);
                        if octa::ui::menu_entry::menu_entry(
                            ui,
                            &octa::i18n::t("cloud.versions"),
                            &octa::i18n::t("cloud.versions_hint"),
                            (!kind.keeps_versions())
                                .then(|| octa::i18n::t("greyed.no_cloud_versions"))
                                .as_deref(),
                        ) {
                            action.versions = Some((conn_id.to_string(), entry.key.clone()));
                            ui.close();
                        }
                        if octa::ui::menu_entry::menu_entry(
                            ui,
                            &octa::i18n::t("cloud.load_into_db"),
                            &octa::i18n::t("cloud.load_into_db_hint"),
                            (!ctx.can_load)
                                .then(|| octa::i18n::t("greyed.need_writable_db"))
                                .as_deref(),
                        ) {
                            action.load_into_db = Some((conn_id.to_string(), entry.key.clone()));
                            ui.close();
                        }
                        add_library_entry(ui, action, &entry.name, conn_id, &entry.key);
                    });
                }
            }
            skip_rows(ui, &mut skipped, pitch);
        }
    }
}

/// What to do with a cloud object or folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloudObjOp {
    Copy,
    Move,
    Delete,
}

/// **Add as library...** on a cloud root, folder or object: the library
/// form opens with it, named after `name` without its extension.
fn add_library_entry(
    ui: &mut egui::Ui,
    action: &mut CloudTreeAction,
    name: &str,
    conn_id: &str,
    key: &str,
) {
    if ui
        .button(octa::i18n::t("library.add_as"))
        .on_hover_text(octa::i18n::t("library.add_as_hint"))
        .clicked()
    {
        let stem = name
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(name)
            .split('.')
            .next()
            .unwrap_or(name);
        action.add_library = Some((stem.to_string(), conn_id.to_string(), key.to_string()));
        ui.close();
    }
}

/// Why nothing can be written to a connection of `kind`, for the entries
/// that write: a Hugging Face dataset is read-only whatever its settings say.
fn read_only_why(kind: CloudKind) -> Option<String> {
    (!kind.writable()).then(|| octa::i18n::t("greyed.hf_read_only"))
}

/// The folder menu's "Save the active tab here...".
fn save_here_entry(
    ui: &mut egui::Ui,
    action: &mut CloudTreeAction,
    conn_id: &str,
    folder: &str,
    kind: CloudKind,
) {
    if octa::ui::menu_entry::menu_entry(
        ui,
        &octa::i18n::t("cloud.save_here"),
        &octa::i18n::t("cloud.save_here_hint"),
        read_only_why(kind).as_deref(),
    ) {
        action.save_here = Some((conn_id.to_string(), folder.to_string()));
        ui.close();
    }
}

/// Copy / Move / Delete entries, shared by the folder and file context menus so
/// a folder and an object offer exactly the same three actions (the recursion
/// is implied by the trailing `/` on a folder key).
///
/// `targets` is what the action applies to: the whole batch selection when the
/// clicked row belongs to one, otherwise just that row. The count is shown in
/// the label for a batch, mirroring the Union entry, so it is obvious before
/// clicking that this is about more than the row under the pointer.
fn object_op_menu(
    ui: &mut egui::Ui,
    targets: Vec<CloudSelection>,
    action: &mut CloudTreeAction,
    kind: CloudKind,
) {
    ui.separator();
    let n = targets.len();
    let read_only = read_only_why(kind);
    for (label, hint, op) in [
        ("cloud.copy_to", "cloud.copy_to_hint", CloudObjOp::Copy),
        ("cloud.move_to", "cloud.move_to_hint", CloudObjOp::Move),
        ("common.delete", "cloud.delete_hint", CloudObjOp::Delete),
    ] {
        let text = if n > 1 {
            format!("{} ({n})", octa::i18n::t(label))
        } else {
            octa::i18n::t(label)
        };
        // Copying out of a read-only source is fine; moving or deleting is not.
        let why = (op != CloudObjOp::Copy)
            .then_some(read_only.as_deref())
            .flatten();
        if octa::ui::menu_entry::menu_entry(ui, &text, &octa::i18n::t(hint), why) {
            action.object_op = Some((targets.clone(), op));
            ui.close();
        }
    }
}

/// Run `body` inside a left-indented horizontal row, returning its value.
fn indented<R>(ui: &mut egui::Ui, indent: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_space(indent);
        body(ui)
    })
    .inner
}

/// Short provider label shown after a connection name (no logos - those carry
/// trademark constraints; the short name distinguishes providers at a glance).
fn kind_short(kind: CloudKind) -> &'static str {
    match kind {
        CloudKind::S3 => "S3",
        CloudKind::AzureBlob => "Azure",
        CloudKind::Gcs => "GCS",
        CloudKind::Sftp => "SFTP",
        CloudKind::WebDav => "WebDAV",
        CloudKind::HuggingFace => "Hugging Face",
    }
}

/// Inline metadata shown after a file's name: its size and/or the full
/// last-modified timestamp (to the second, UTC). Empty when neither is known.
fn format_entry_meta(
    size: Option<u64>,
    modified: Option<&chrono::DateTime<chrono::Utc>>,
) -> String {
    let ts = modified.map(|m| m.format("%Y-%m-%d %H:%M:%S").to_string());
    match (size, ts) {
        (Some(sz), Some(t)) => format!("  ({}, {})", human_size(sz), t),
        (Some(sz), None) => format!("  ({})", human_size(sz)),
        (None, Some(t)) => format!("  ({})", t),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
#[path = "cloud_tree_tests.rs"]
mod tests;
