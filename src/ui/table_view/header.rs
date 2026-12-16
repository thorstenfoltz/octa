//! Header rendering: column boxes, sort arrows, drag-reorder hooks, resize
//! handles, and the right-click context menu. Split out of [`super`] (the
//! 2,300-line table_view.rs) for navigability; no behaviour change.

use egui::{Align2, Color32, CursorIcon, RichText, Sense, Ui, Vec2};

use crate::data::{DataTable, MarkKey};

use super::{
    COL_INDEX_HEIGHT, DEFAULT_COL_WIDTH, FACET_HIT_WIDTH, FACET_ICON_SIZE, HEADER_CONTROLS_WIDTH,
    MIN_COL_WIDTH, MIN_ROW_HEIGHT, RESIZE_HANDLE_WIDTH, ROW_RESIZE_HANDLE_HEIGHT, SORT_ARROW_SIZE,
    TableInteraction, TableViewState, base_row_height, col_index_letter, compute_optimal_col_width,
    mark_submenu,
};

pub(super) fn draw_header_direct(
    ui: &mut Ui,
    painter: &egui::Painter,
    table: &DataTable,
    state: &mut TableViewState,
    interaction: &mut TableInteraction,
    cx: &super::PaintCtx<'_>,
) {
    // Destructured so the body keeps the names it already used.
    let super::PaintCtx {
        colors,
        left_x,
        top_y,
        panel_rect,
        font_size,
        filtered_rows,
        binary_display_mode,
        column_filters,
        hidden_columns,
        num_fmt,
        frozen_cols,
        frozen_width,
        readonly,
        ..
    } = *cx;
    let header_h = super::header_height(font_size);
    let scale = super::header_scale(font_size);
    let colors = &colors;
    let rn_rect = egui::Rect::from_min_size(
        egui::pos2(left_x, top_y),
        Vec2::new(state.row_number_width, header_h),
    );
    let header_clip = egui::Rect::from_min_max(
        egui::pos2(panel_rect.left(), top_y),
        egui::pos2(panel_rect.right(), top_y + header_h),
    );

    let data_left = left_x + state.row_number_width;
    let frozen_right = data_left + frozen_width;
    let col_clip = egui::Rect::from_min_max(
        egui::pos2(data_left, top_y),
        egui::pos2(panel_rect.right(), top_y + header_h),
    );
    let col_painter = painter.with_clip_rect(col_clip);
    // Frozen columns paint inside the fixed band at the left edge; scrolled
    // columns are clipped to start after it so they slide underneath. With
    // no frozen band these reduce to the original single clip.
    let frozen_clip = egui::Rect::from_min_max(
        egui::pos2(data_left, top_y),
        egui::pos2(frozen_right, top_y + header_h),
    );
    let scrolled_clip = egui::Rect::from_min_max(
        egui::pos2(frozen_right, top_y),
        egui::pos2(panel_rect.right(), top_y + header_h),
    );
    // Interaction clamps: frozen columns only react inside their band, and
    // scrolled columns must not steal clicks from under it. With no frozen
    // band the scrolled clamp stays the full panel, as before.
    let frozen_interact = egui::Rect::from_min_max(
        egui::pos2(data_left, panel_rect.top()),
        egui::pos2(frozen_right, panel_rect.bottom()),
    );
    let scrolled_interact = if frozen_cols > 0 {
        egui::Rect::from_min_max(egui::pos2(frozen_right, panel_rect.top()), panel_rect.max)
    } else {
        panel_rect
    };

    let mut col_starts: Vec<f32> = Vec::with_capacity(table.col_count());

    let mut x_frozen = data_left;
    let mut x_scrolled = data_left + frozen_width - state.scroll_x;

    for (col_idx, col) in table.columns.iter().enumerate() {
        let is_frozen = col_idx < frozen_cols;
        let x = if is_frozen { x_frozen } else { x_scrolled };
        let region_clip = if is_frozen {
            frozen_clip
        } else {
            scrolled_clip
        };
        let interact_clip = if is_frozen {
            frozen_interact
        } else {
            scrolled_interact
        };
        let region_painter = painter.with_clip_rect(region_clip);
        // Hidden columns collapse to zero width and skip every paint /
        // interaction inside this loop. col_idx arithmetic is otherwise
        // unchanged so col_widths, marks, edits, sort arrows, selected_cols
        // - everything keyed by col_idx - stays correct.
        let hidden = hidden_columns.contains(&col_idx);
        let w = if hidden {
            0.0
        } else {
            state
                .col_widths
                .get(col_idx)
                .copied()
                .unwrap_or(DEFAULT_COL_WIDTH)
        };

        col_starts.push(x);

        if hidden {
            // No header paint, no resize handle, no x advance.
            continue;
        }

        let rect = egui::Rect::from_min_size(egui::pos2(x, top_y), Vec2::new(w, header_h));

        let is_dragging = state.dragging_col == Some(col_idx);
        let is_drop_target = state.drag_drop_target == Some(col_idx);
        let is_col_selected = state.selected_cols.contains(&col_idx);

        let header_bg = if is_dragging {
            Color32::from_rgba_unmultiplied(
                colors.bg_header.r(),
                colors.bg_header.g(),
                colors.bg_header.b(),
                120,
            )
        } else if is_drop_target || is_col_selected {
            colors.bg_selected
        } else {
            colors.bg_header
        };

        region_painter.rect_filled(rect, 0.0, header_bg);

        // --- Column index letter + number at top ---
        let index_text = format!("{} ({})", col_index_letter(col_idx), col_idx + 1);
        let index_galley = painter.layout_no_wrap(
            index_text,
            egui::FontId::new((font_size * 0.7).round(), egui::FontFamily::Monospace),
            colors.text_muted,
        );
        let index_clip = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 4.0, rect.top()),
            egui::pos2(rect.right() - 4.0, rect.top() + COL_INDEX_HEIGHT * scale),
        )
        .intersect(region_clip);
        painter.with_clip_rect(index_clip).galley(
            egui::pos2(rect.left() + 6.0, rect.top() + 1.0),
            index_galley,
            Color32::TRANSPARENT,
        );

        // --- Sort arrows (right side, vertically centered below index) ---
        let arrows_total_w = SORT_ARROW_SIZE * 2.0 + 2.0;
        let arrows_x = rect.right() - RESIZE_HANDLE_WIDTH - arrows_total_w - 2.0;
        let content_top = rect.top() + COL_INDEX_HEIGHT * scale;
        let content_center_y = (content_top + rect.bottom()) / 2.0;

        // --- Facet funnel, just left of the sort arrows ---
        //
        // The drawn glyph and the thing you click are DIFFERENT rectangles.
        // A target the size of an 11px icon is a target nobody can hit,
        // especially wedged between two sort arrows and a resize handle;
        // the click area is therefore wider than the glyph and spans the
        // full content height, so the funnel does not have to be hit
        // vertically either.
        let facet_centre = egui::pos2(arrows_x - 4.0 - FACET_HIT_WIDTH / 2.0, content_center_y);
        let facet_rect =
            egui::Rect::from_center_size(facet_centre, Vec2::new(FACET_ICON_SIZE, FACET_ICON_SIZE));
        let facet_hit = egui::Rect::from_min_max(
            egui::pos2(facet_centre.x - FACET_HIT_WIDTH / 2.0, content_top),
            egui::pos2(facet_centre.x + FACET_HIT_WIDTH / 2.0, rect.bottom()),
        );

        // --- Column name (below index, before the funnel) ---
        let name_clip_right = rect.right() - HEADER_CONTROLS_WIDTH;
        debug_assert!(
            (name_clip_right - (facet_hit.left() - 2.0)).abs() < 0.01,
            "HEADER_CONTROLS_WIDTH no longer matches the funnel and arrows"
        );
        let cell_clip = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 4.0, content_top),
            egui::pos2(name_clip_right.max(rect.left() + 4.0), rect.bottom()),
        )
        .intersect(region_clip);

        // --- Column name: inline edit or label ---
        let is_editing_name = state
            .editing_col_name
            .as_ref()
            .map(|(idx, _)| *idx == col_idx)
            .unwrap_or(false);

        if is_editing_name {
            let name_edit_rect = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 4.0, content_top),
                egui::pos2(
                    name_clip_right.max(rect.left() + 40.0),
                    content_top + 18.0 * scale,
                ),
            )
            .intersect(region_clip);
            if name_edit_rect.width() > 10.0 {
                let edit_id = ui.id().with(("col_name_edit", col_idx));
                if let Some((_, ref mut buf)) = state.editing_col_name {
                    let edit = egui::TextEdit::singleline(buf)
                        .id(edit_id)
                        .font(egui::FontId::new(font_size, egui::FontFamily::Proportional))
                        .frame(egui::Frame::NONE)
                        .desired_width(name_edit_rect.width());
                    let edit_response = ui.put(name_edit_rect, edit);
                    if state.edit_col_needs_focus {
                        edit_response.request_focus();
                        // Select the whole name so the user can type to replace
                        // it immediately - same behaviour as editing a cell.
                        if let Some(mut te_state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                            let ccursor_range = egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(buf.len()),
                            );
                            te_state.cursor.set_char_range(Some(ccursor_range));
                            te_state.store(ui.ctx(), edit_id);
                        }
                        state.edit_col_needs_focus = false;
                    }
                    if edit_response.lost_focus() {
                        interaction.rename_column = Some((col_idx, buf.clone()));
                        state.editing_col_name = None;
                    }
                }
            }
        } else {
            let name_galley = painter.layout_no_wrap(
                col.name.clone(),
                egui::FontId::new(font_size, egui::FontFamily::Proportional),
                colors.text_header,
            );
            let name_size = name_galley.size();
            painter.with_clip_rect(cell_clip).galley(
                egui::pos2(rect.left() + 6.0, content_top + 1.0),
                name_galley,
                Color32::TRANSPARENT,
            );
            // Active column-filter marker. A small accent-filled disc beside
            // the column name (not a triangle - the sort indicator already
            // owns the ▼/▲ glyphs to the right). Painted only when this
            // column has an active filter so unfiltered headers look
            // unchanged.
            if column_filters.contains_key(&col_idx) {
                let dot_center = egui::pos2(
                    rect.left() + 6.0 + name_size.x + 8.0,
                    content_top + 1.0 + name_size.y / 2.0,
                );
                painter
                    .with_clip_rect(cell_clip)
                    .circle_filled(dot_center, 3.5, colors.accent);
            }
        }

        // Data type subtitle
        let type_galley = painter.layout_no_wrap(
            crate::data::type_label(&col.data_type).into_owned(),
            egui::FontId::new((font_size * 0.7).round(), egui::FontFamily::Monospace),
            colors.text_muted,
        );
        painter.with_clip_rect(cell_clip).galley(
            egui::pos2(
                rect.left() + 6.0,
                rect.bottom() - type_galley.size().y - 2.0,
            ),
            type_galley,
            Color32::TRANSPARENT,
        );

        // --- Sort arrows: up triangle (asc) and down triangle (desc) ---
        let asc_rect = egui::Rect::from_center_size(
            egui::pos2(arrows_x + SORT_ARROW_SIZE / 2.0, content_center_y),
            Vec2::new(SORT_ARROW_SIZE, SORT_ARROW_SIZE),
        );
        let desc_rect = egui::Rect::from_center_size(
            egui::pos2(
                arrows_x + SORT_ARROW_SIZE + 2.0 + SORT_ARROW_SIZE / 2.0,
                content_center_y,
            ),
            Vec2::new(SORT_ARROW_SIZE, SORT_ARROW_SIZE),
        );

        // Up arrow (sort ascending)
        if asc_rect.intersects(region_clip) {
            let asc_response = ui.interact(
                asc_rect.intersect(region_clip),
                ui.id().with(("sort_asc", col_idx)),
                Sense::click(),
            );
            let arrow_color = if asc_response.hovered() {
                colors.accent
            } else {
                colors.text_muted
            };
            let cx = asc_rect.center().x;
            let cy = asc_rect.center().y;
            let s = 4.0;
            region_painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(cx, cy - s),
                    egui::pos2(cx + s, cy + s),
                    egui::pos2(cx - s, cy + s),
                ],
                arrow_color,
                egui::Stroke::NONE,
            ));
            if asc_response.clicked() {
                interaction.sort_rows_asc_by = Some(col_idx);
            }
        }

        // --- Facet funnel: the fast door onto this column's value filter ---
        if facet_hit.intersects(region_clip) {
            let facet_response = ui.interact(
                facet_hit.intersect(region_clip),
                ui.id().with(("facet", col_idx)),
                Sense::click(),
            );
            let active = column_filters.contains_key(&col_idx);
            let open = state.facet_col == Some(col_idx);
            let lit = facet_response.hovered() || open || active;
            // Lit for all three reasons a funnel is worth noticing: the
            // pointer is on it, its popup is open, or the column is filtered.
            let funnel_color = if lit {
                colors.accent
            } else {
                colors.text_muted
            };
            // A hovered or open funnel gets a backing plate, so the thing
            // you can click looks like a thing you can click. Without it the
            // target is invisible and has to be found by accident.
            if facet_response.hovered() || open {
                region_painter.rect_filled(
                    facet_hit
                        .intersect(region_clip)
                        .shrink2(Vec2::new(0.0, 2.0)),
                    3.0,
                    colors.accent.gamma_multiply(0.18),
                );
            }
            if facet_response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            draw_funnel(&region_painter, facet_rect, funnel_color);
            let facet_response = facet_response.on_hover_text(crate::i18n::t("facet.open_hint"));
            if facet_response.clicked() {
                // Toggle: a second click on the same funnel closes it.
                if state.facet_col == Some(col_idx) {
                    state.facet_col = None;
                } else {
                    open_facet(state, col_idx);
                }
            }
            if state.facet_col == Some(col_idx) {
                draw_facet_popup(ui, &facet_response, table, col_idx, state, interaction, cx);
            }
        }

        // Down arrow (sort descending)
        if desc_rect.intersects(region_clip) {
            let desc_response = ui.interact(
                desc_rect.intersect(region_clip),
                ui.id().with(("sort_desc", col_idx)),
                Sense::click(),
            );
            let arrow_color = if desc_response.hovered() {
                colors.accent
            } else {
                colors.text_muted
            };
            let cx = desc_rect.center().x;
            let cy = desc_rect.center().y;
            let s = 4.0;
            region_painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(cx, cy + s),
                    egui::pos2(cx + s, cy - s),
                    egui::pos2(cx - s, cy - s),
                ],
                arrow_color,
                egui::Stroke::NONE,
            ));
            if desc_response.clicked() {
                interaction.sort_rows_desc_by = Some(col_idx);
            }
        }

        // Right border
        region_painter.line_segment(
            [rect.right_top(), rect.right_bottom()],
            egui::Stroke::new(0.5_f32, colors.border_subtle),
        );

        // Resize handle
        let resize_rect = egui::Rect::from_min_size(
            egui::pos2(rect.right() - RESIZE_HANDLE_WIDTH / 2.0, rect.top()),
            Vec2::new(RESIZE_HANDLE_WIDTH, header_h),
        );

        // Header click + drag (area excluding resize handle and sort arrows).
        // Skipped while this column's name is being edited so the inline rename
        // TextEdit owns clicks - otherwise clicking to reposition the caret hits
        // this interaction, the field loses focus and the rename commits. Mirrors
        // the cell edit guard in rows.rs. Renaming still commits on real focus
        // loss (Enter / Esc / clicking elsewhere).
        // Stops at the FUNNEL, not at the sort arrows.
        //
        // This rect is registered after the arrows and the funnel, so in
        // egui it sits on top of them and wins their clicks. The arrows
        // already worked because the rect stopped short of `arrows_x`; the
        // funnel sits left of that and was therefore swallowed, which is
        // why it took several clicks and selected the column first.
        let header_interact_rect = egui::Rect::from_min_size(
            egui::pos2(x, top_y),
            Vec2::new((facet_hit.left() - x).max(0.0), header_h),
        );

        if !is_editing_name
            && header_interact_rect.width() > 0.0
            && header_interact_rect.intersects(interact_clip)
        {
            let visible_interact = header_interact_rect.intersect(interact_clip);
            let header_response = ui.interact(
                visible_interact,
                ui.id().with(("col_header", col_idx)),
                Sense::click_and_drag(),
            );

            // Optional per-column hover description (Summary tab explains each
            // statistic; empty for ordinary tables).
            let header_response = match state.header_tooltips.get(col_idx) {
                Some(tip) if !tip.is_empty() => header_response.on_hover_text(tip),
                _ if table.column_is_locked(col_idx) => {
                    header_response.on_hover_text(crate::i18n::t("greyed.column_variant"))
                }
                _ => header_response,
            };

            if header_response.hovered() && state.dragging_col.is_none() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }

            if header_response.double_clicked() && state.dragging_col.is_none() && !readonly {
                state.editing_col_name = Some((col_idx, col.name.clone()));
                state.edit_col_needs_focus = true;
            }

            if header_response.clicked() && state.dragging_col.is_none() {
                interaction.header_col_clicked = Some(col_idx);
                state.selected_cell = state.selected_cell.map(|(r, _)| (r, col_idx));

                // Multi-select columns with Ctrl, toggle; without Ctrl, exclusive select
                let modifiers = ui.input(|i| i.modifiers);
                if modifiers.command {
                    // Toggle this column in the selection
                    if state.selected_cols.contains(&col_idx) {
                        state.selected_cols.remove(&col_idx);
                    } else {
                        state.selected_cols.insert(col_idx);
                    }
                } else if modifiers.shift && !state.selected_cols.is_empty() {
                    // Range select: from min/max of current selection to this column
                    let min_col = *state.selected_cols.iter().min().unwrap();
                    let max_col = *state.selected_cols.iter().max().unwrap();
                    let range_start = min_col.min(col_idx);
                    let range_end = max_col.max(col_idx);
                    state.selected_cols.clear();
                    for c in range_start..=range_end {
                        state.selected_cols.insert(c);
                    }
                } else {
                    // Exclusive selection
                    state.selected_cols.clear();
                    state.selected_cols.insert(col_idx);
                    state.selected_rows.clear();
                    state.selected_cells.clear();
                }
            }

            // Right-click on header: context menu
            header_response.context_menu(|ui| {
                ui.label(
                    RichText::new(crate::i18n::t("gui.header_column").replace("{name}", &col.name))
                        .strong()
                        .size(11.0),
                );
                if readonly {
                    ui.weak(crate::i18n::t("context_menu.header_row_readonly"));
                }
                ui.separator();
                if ui
                    .add_enabled(
                        !readonly,
                        egui::Button::new(crate::i18n::t("header.rename")),
                    )
                    .clicked()
                {
                    state.editing_col_name = Some((col_idx, col.name.clone()));
                    state.edit_col_needs_focus = true;
                    ui.close();
                }
                ui.separator();
                ui.label(
                    RichText::new(crate::i18n::t("context_menu.sec_clipboard"))
                        .strong()
                        .size(11.0),
                );
                if ui.button(crate::i18n::t("header.copy")).clicked() {
                    if !state.selected_cols.contains(&col_idx) {
                        state.selected_cols.clear();
                        state.selected_cols.insert(col_idx);
                    }
                    interaction.ctx_copy = true;
                    ui.close();
                }
                if ui
                    .add_enabled(!readonly, egui::Button::new(crate::i18n::t("header.cut")))
                    .clicked()
                {
                    if !state.selected_cols.contains(&col_idx) {
                        state.selected_cols.clear();
                        state.selected_cols.insert(col_idx);
                    }
                    interaction.ctx_cut = true;
                    ui.close();
                }
                if ui
                    .add_enabled(!readonly, egui::Button::new(crate::i18n::t("header.paste")))
                    .clicked()
                {
                    interaction.ctx_paste = true;
                    ui.close();
                }
                ui.separator();
                // Multi-column when the right-clicked column is part of the
                // existing column selection - mirrors the Copy / Cut handling
                // above so the user can mark every selected column in one go.
                let col_anchor = MarkKey::Column(col_idx);
                let col_keys: Vec<MarkKey> =
                    if state.selected_cols.contains(&col_idx) && state.selected_cols.len() > 1 {
                        let mut cs: Vec<usize> = state.selected_cols.iter().copied().collect();
                        cs.sort_unstable();
                        cs.into_iter().map(MarkKey::Column).collect()
                    } else {
                        vec![col_anchor.clone()]
                    };
                mark_submenu(ui, col_keys, &col_anchor, table, interaction);
                ui.separator();
                if ui.button(crate::i18n::t("header.sort_az")).clicked() {
                    interaction.sort_rows_asc_by = Some(col_idx);
                    ui.close();
                }
                if ui.button(crate::i18n::t("header.sort_za")).clicked() {
                    interaction.sort_rows_desc_by = Some(col_idx);
                    ui.close();
                }
                // The same popup the header funnel opens, so a right-click
                // and a funnel click give one filter, Shapes included.
                if ui.button(crate::i18n::t("header.filter_values")).clicked() {
                    open_facet(state, col_idx);
                    ui.close();
                }
                if ui
                    .button(crate::i18n::t("analyse_menu.value_frequency"))
                    .clicked()
                {
                    interaction.ctx_value_frequency = Some(col_idx);
                    ui.close();
                }
                if crate::ui::menu_entry::menu_entry(
                    ui,
                    &crate::i18n::t("edit_menu.number_format"),
                    &crate::i18n::t("edit_menu.number_format_hint"),
                    (!crate::data::is_numeric_data_type(&col.data_type))
                        .then(|| crate::i18n::t("greyed.need_numeric"))
                        .as_deref(),
                ) {
                    interaction.ctx_column_format = Some(col_idx);
                    ui.close();
                }
                // Hides the whole column selection when this column is part
                // of it; the last visible column stays.
                let several =
                    state.selected_cols.len() > 1 && state.selected_cols.contains(&col_idx);
                let hiding = if several {
                    state.selected_cols.len()
                } else {
                    1
                };
                let visible = table.col_count().saturating_sub(hidden_columns.len());
                if crate::ui::menu_entry::menu_entry(
                    ui,
                    &crate::i18n::t(if several {
                        "edit_menu.hide_columns"
                    } else {
                        "header.hide_column"
                    }),
                    &crate::i18n::t("edit_menu.hide_columns_hint"),
                    (hiding >= visible)
                        .then(|| crate::i18n::t("greyed.last_visible_col"))
                        .as_deref(),
                ) {
                    interaction.ctx_hide_column = Some(col_idx);
                    ui.close();
                }
                if ui
                    .button(crate::i18n::t("context_menu.freeze_to_here"))
                    .clicked()
                {
                    state.frozen_cols = col_idx + 1;
                    ui.close();
                }
                if crate::ui::menu_entry::menu_entry(
                    ui,
                    &crate::i18n::t("context_menu.unfreeze"),
                    "",
                    (state.frozen_cols == 0)
                        .then(|| crate::i18n::t("greyed.need_frozen"))
                        .as_deref(),
                ) {
                    state.frozen_cols = 0;
                    ui.close();
                }
                if ui
                    .button(crate::i18n::t("header.copy_column_names"))
                    .clicked()
                {
                    // Multi-column when the right-clicked column is part of
                    // an existing column selection; otherwise just this one.
                    let names: Vec<String> = if state.selected_cols.contains(&col_idx)
                        && state.selected_cols.len() > 1
                    {
                        let mut ordered: Vec<usize> = state.selected_cols.iter().copied().collect();
                        ordered.sort_unstable();
                        ordered
                            .into_iter()
                            .filter_map(|i| table.columns.get(i).map(|c| c.name.clone()))
                            .collect()
                    } else {
                        vec![col.name.clone()]
                    };
                    ui.ctx().copy_text(names.join("\n"));
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(
                        !readonly,
                        egui::Button::new(crate::i18n::t("toolbar.insert_column")),
                    )
                    .clicked()
                {
                    interaction.header_col_clicked = Some(col_idx);
                    interaction.ctx_insert_column = true;
                    ui.close();
                }
                let delete_cols = clicked_columns(state, col_idx);
                if ui
                    .add_enabled(
                        !readonly,
                        egui::Button::new(crate::i18n::t(delete_label(&delete_cols))),
                    )
                    .clicked()
                {
                    interaction.ctx_delete_columns = delete_cols;
                    ui.close();
                }
                // The whole selection when the right-clicked column is in it,
                // as Delete and Copy column names do.
                let retype_cols = clicked_columns(state, col_idx);
                ui.add_enabled_ui(!readonly, |ui| {
                    ui.menu_button(crate::i18n::t("retype.menu"), |ui| {
                        // Every target is offered, including ones that will not
                        // convert every value: `retype` converts what parses and
                        // leaves the rest as text, and the caller raises the
                        // Change type dialog when that is about to happen. The
                        // old all-or-nothing gate greyed this submenu out on
                        // exactly the messy columns it was wanted for.
                        let menu_hint = crate::i18n::t(if retype_cols.len() > 1 {
                            "retype.menu_hint_many"
                        } else {
                            "retype.menu_hint"
                        });
                        for &target in crate::data::retype::TargetType::ALL {
                            let is_current = retype_cols.iter().all(|&c| {
                                table
                                    .columns
                                    .get(c)
                                    .is_some_and(|ci| target.is_type_of(&ci.data_type))
                            });
                            let label = crate::i18n::t(target.i18n_key());
                            let label = if is_current {
                                format!("{label} {}", crate::i18n::t("retype.current_marker"))
                            } else {
                                label
                            };
                            let btn = ui.add_enabled(!is_current, egui::Button::new(label));
                            let btn = if is_current {
                                btn.on_disabled_hover_text(crate::i18n::t("retype.current_hint"))
                            } else {
                                btn.on_hover_text(&menu_hint)
                            };
                            if btn.clicked() {
                                interaction.change_col_type = Some((retype_cols.clone(), target));
                                ui.close();
                            }
                        }
                    });
                });
                ui.separator();
                if move_entry(
                    ui,
                    "header.move_left",
                    readonly,
                    col_idx == 0,
                    "greyed.col_first",
                ) {
                    state.selected_cell = state
                        .selected_cell
                        .map(|(r, _)| (r, col_idx))
                        .or(Some((0, col_idx)));
                    interaction.ctx_move_col_left = true;
                    ui.close();
                }
                if move_entry(
                    ui,
                    "header.move_right",
                    readonly,
                    col_idx + 1 >= table.col_count(),
                    "greyed.col_last",
                ) {
                    state.selected_cell = state
                        .selected_cell
                        .map(|(r, _)| (r, col_idx))
                        .or(Some((0, col_idx)));
                    interaction.ctx_move_col_right = true;
                    ui.close();
                }
            });

            // Drag start
            if header_response.drag_started() && !readonly {
                state.dragging_col = Some(col_idx);
                state.drag_drop_target = Some(col_idx);
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }

            if header_response.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                if let Some(pointer_pos) = header_response.interact_pointer_pos() {
                    let target = super::drag_target_at_x(
                        pointer_pos.x - data_left,
                        &state.col_widths,
                        frozen_cols,
                        frozen_width,
                        state.scroll_x,
                    );
                    state.drag_drop_target = Some(target);
                }
            }

            if header_response.drag_stopped() {
                if let (Some(from), Some(to)) = (state.dragging_col, state.drag_drop_target)
                    && from != to
                {
                    interaction.col_drag_move = Some((from, to));
                }
                state.dragging_col = None;
                state.drag_drop_target = None;
            }
        }

        // Resize handle interaction
        if resize_rect.intersects(interact_clip) {
            let resize_response = ui.interact(
                resize_rect.intersect(interact_clip),
                ui.id().with(("col_resize", col_idx)),
                Sense::click_and_drag(),
            );

            if resize_response.hovered()
                || resize_response.dragged()
                || resize_response.is_pointer_button_down_on()
            {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }

            if resize_response.drag_started() {
                state.resizing_col = Some(col_idx);
            }

            if let Some(resizing) = state.resizing_col
                && resizing == col_idx
                && resize_response.dragged()
            {
                let delta = resize_response.drag_delta().x;
                if let Some(width) = state.col_widths.get_mut(col_idx) {
                    *width = (*width + delta).max(MIN_COL_WIDTH);
                }
            }

            if resize_response.drag_stopped() {
                state.resizing_col = None;
                state.invalidate_row_heights();
            }

            // Double-click on the seam -> fit-to-content (best fit) for the
            // column to the LEFT of the seam.
            if resize_response.double_clicked() {
                let optimal = compute_optimal_col_width(
                    ui,
                    table,
                    filtered_rows,
                    col_idx,
                    font_size,
                    binary_display_mode,
                    num_fmt,
                );
                if let Some(w) = state.col_widths.get_mut(col_idx) {
                    *w = optimal;
                }
                state.invalidate_row_heights();
            }
        }

        if is_frozen {
            x_frozen += w;
        } else {
            x_scrolled += w;
        }
    }

    // Drop indicator line
    if let (Some(from), Some(to)) = (state.dragging_col, state.drag_drop_target)
        && from != to
    {
        let target_x = col_starts.get(to).copied().unwrap_or(x_scrolled);
        let indicator_x = if to > from {
            target_x
                + state
                    .col_widths
                    .get(to)
                    .copied()
                    .unwrap_or(DEFAULT_COL_WIDTH)
        } else {
            target_x
        };
        let indicator_x = indicator_x.clamp(left_x + state.row_number_width, panel_rect.right());
        col_painter.line_segment(
            [
                egui::pos2(indicator_x, top_y),
                egui::pos2(indicator_x, top_y + header_h),
            ],
            egui::Stroke::new(3.0_f32, colors.accent),
        );
    }

    // Row number header (pinned)
    painter
        .with_clip_rect(header_clip)
        .rect_filled(rn_rect, 0.0, colors.bg_header);
    painter.with_clip_rect(header_clip).text(
        rn_rect.center(),
        Align2::CENTER_CENTER,
        "#",
        egui::FontId::new(font_size, egui::FontFamily::Monospace),
        colors.text_muted,
    );

    // The same gesture as the per-row seam in the gutter below, one level up:
    // drag the corner's bottom edge to set the height of every row at once,
    // double-click to fit them all to their content. It writes a single value
    // rather than an entry per row, so an 11 M-row table costs nothing.
    let corner_seam = egui::Rect::from_min_max(
        egui::pos2(
            rn_rect.left(),
            rn_rect.bottom() - ROW_RESIZE_HANDLE_HEIGHT * 0.5,
        ),
        egui::pos2(
            rn_rect.right(),
            rn_rect.bottom() + ROW_RESIZE_HANDLE_HEIGHT * 0.5,
        ),
    );
    let resp = super::seam_interact(ui, corner_seam, ui.id().with("all_rows_resize"));
    let default_height = base_row_height(font_size);
    if resp.dragged() {
        let from = state.uniform_row_height.unwrap_or(default_height);
        let h = (from + resp.drag_delta().y).max(MIN_ROW_HEIGHT);
        state.uniform_row_height = Some(h);
        state.invalidate_row_heights();
    }
    if resp.drag_stopped() {
        state.invalidate_row_heights();
    }
    // Fit every row to its content, hand-dragged ones included: the corner is
    // the "all rows" control, the same as Edit > Auto-fit All Rows.
    if resp.double_clicked() {
        state.fit_all_rows();
        interaction.fit_rows_wants_wrap = !cx.cell_line_breaks;
    }
}

/// Paint a filter funnel: a cone over a stem. Two convex shapes rather than
/// one polygon, because a funnel outline is concave and `convex_polygon`
/// would fill across the neck.
fn draw_funnel(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let (l, r, t) = (rect.left(), rect.right(), rect.top());
    let cx = rect.center().x;
    let neck_y = t + rect.height() * 0.55;
    painter.add(egui::Shape::convex_polygon(
        vec![egui::pos2(l, t), egui::pos2(r, t), egui::pos2(cx, neck_y)],
        color,
        egui::Stroke::NONE,
    ));
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(cx - 1.0, neck_y),
            egui::pos2(cx + 1.0, rect.bottom()),
        ),
        0.0,
        color,
    );
}

/// The facet popup: the column's most common values with their counts, each
/// with a checkbox, writing the same `column_filters` allow-set the Column
/// Filter modal writes. A faster door onto that state, never a second filter.
/// Open the facet popup on `col_idx`, freshly seeded from the live filter.
/// Shared by the funnel click and the header menu's **Filter values...**.
fn open_facet(state: &mut TableViewState, col_idx: usize) {
    state.facet_col = Some(col_idx);
    state.facet_search.clear();
    state.facet_needs_seed = true;
    state.facet_cache_key = None;
    state.facet_shape_cache = None;
}

/// The popup's shape list for `col_idx`: `(shape, count, example)`, most
/// common first.
fn facet_shape_rows(
    table: &DataTable,
    col_idx: usize,
    detail: crate::data::shapes::ShapeDetail,
) -> Vec<(String, usize, String)> {
    crate::data::shapes::shape_frequency(table, col_idx, detail)
        .shapes
        .into_iter()
        .map(|s| (s.shape, s.count, s.example))
        .collect()
}

/// Words / Exact under the Shapes switch. A flip carries the ticks across
/// (the values the ticked shapes cover, shaped the new way) and relists the
/// shapes at once.
fn draw_shape_detail_switch(
    ui: &mut Ui,
    table: &DataTable,
    col_idx: usize,
    state: &mut TableViewState,
    detail: &mut crate::data::shapes::ShapeDetail,
    interaction: &mut TableInteraction,
) {
    use crate::data::shapes::{ShapeDetail, shape_of, values_with_shapes};
    let mut pick = *detail;
    crate::ui::control_row::control_row(ui, |ui| {
        for (d, label, hint) in [
            (
                ShapeDetail::Words,
                "facet.detail_words",
                "facet.detail_words_hint",
            ),
            (
                ShapeDetail::Exact,
                "facet.detail_exact",
                "facet.detail_exact_hint",
            ),
        ] {
            if ui
                .selectable_label(pick == d, crate::i18n::t(label))
                .on_hover_text(crate::i18n::t(hint))
                .clicked()
            {
                pick = d;
            }
        }
    });
    if pick == *detail {
        return;
    }
    let all_ticked = state.facet_shape_ticked.len() >= state.facet_shape_rows.len();
    state.facet_shape_rows = facet_shape_rows(table, col_idx, pick);
    state.facet_shape_ticked = if all_ticked {
        state
            .facet_shape_rows
            .iter()
            .map(|(s, _, _)| s.clone())
            .collect()
    } else {
        values_with_shapes(table, col_idx, &state.facet_shape_ticked, *detail)
            .iter()
            .map(|v| shape_of(v, pick))
            .collect()
    };
    state.facet_shape_cache = Some((col_idx, pick));
    *detail = pick;
    interaction.shape_detail = Some(pick);
}

fn draw_facet_popup(
    ui: &mut Ui,
    anchor: &egui::Response,
    table: &DataTable,
    col_idx: usize,
    state: &mut TableViewState,
    interaction: &mut TableInteraction,
    cx: &super::PaintCtx<'_>,
) {
    use crate::data::value_frequency::{BinningMode, compute_value_frequency};

    // Recompute only when the column or the search text changes: the pass
    // walks every row, so once per keystroke is the ceiling, not once per
    // frame.
    let key = (col_idx, state.facet_search.clone());
    // On a partial database tab the values live on the server: ask the app,
    // which writes the answer into the cache fields this block fills.
    let waiting = super::facet_values_needed(state, col_idx);
    if let Some(wanted) = &waiting {
        interaction.facet_values_wanted = Some(wanted.clone());
    } else if state.facet_cache_key.as_ref() != Some(&key) {
        // Searching queries the FULL distinct set, not the listed top N, so
        // a value ranked 900th is still findable. That is the expensive
        // path, which is exactly why it only runs with a search term.
        let top_n = if state.facet_search.trim().is_empty() {
            Some(super::FACET_POPUP_TOP_N)
        } else {
            None
        };
        let vf = compute_value_frequency(table, col_idx, top_n, BinningMode::None);
        match vf {
            Some(vf) => {
                state.facet_unique = vf.unique_count;
                state.facet_rows = vf.rows.into_iter().map(|r| (r.label, r.count)).collect();
            }
            None => {
                state.facet_rows.clear();
                state.facet_unique = 0;
            }
        }
        state.facet_cache_key = Some(key);
    }

    // Shapes of the column, computed once per column and detail: no
    // search-driven truncation to redo, so nothing to recompute per keystroke.
    // `detail` follows the Words / Exact switch at once, the Settings value
    // only from the next frame.
    let mut detail = cx.shape_detail;
    if state.facet_shape_cache != Some((col_idx, detail)) {
        state.facet_shape_rows = facet_shape_rows(table, col_idx, detail);
        state.facet_shape_cache = Some((col_idx, detail));
    }

    // Seed the ticks from the live filter, or from everything when the
    // column has none, so the popup opens showing what is currently kept.
    let existing = cx.column_filters.get(&col_idx);
    if state.facet_needs_seed && waiting.is_none() {
        state.facet_ticked = match existing {
            Some(allowed) => allowed.clone(),
            None => state.facet_rows.iter().map(|(v, _)| v.clone()).collect(),
        };
        state.facet_shape_ticked = match existing {
            Some(allowed) => allowed
                .iter()
                .map(|v| crate::data::shapes::shape_of(v, detail))
                .collect(),
            None => state
                .facet_shape_rows
                .iter()
                .map(|(s, _, _)| s.clone())
                .collect(),
        };
        state.facet_needs_seed = false;
    }

    // Before the server's first answer for this opening the cache still holds
    // another column's (or the last opening's) values: list none of them.
    let stale = waiting.is_some()
        && state
            .facet_cache_key
            .as_ref()
            .is_none_or(|(c, _)| *c != col_idx);
    let needle = state.facet_search.trim().to_lowercase();
    let visible: Vec<(String, usize)> = state
        .facet_rows
        .iter()
        .filter(|(v, _)| !stale && (needle.is_empty() || v.to_lowercase().contains(&needle)))
        .cloned()
        .collect();
    let visible_shapes: Vec<(String, usize, String)> = state
        .facet_shape_rows
        .iter()
        .filter(|(s, _, e)| {
            needle.is_empty()
                || s.to_lowercase().contains(&needle)
                || e.to_lowercase().contains(&needle)
        })
        .cloned()
        .collect();
    let hidden = if stale {
        0
    } else {
        state.facet_unique.saturating_sub(state.facet_rows.len())
    };

    let mut close = false;
    let mut apply = false;
    let mut clear = false;
    // `close_behavior` is documented to do nothing once `open()` has been
    // called (egui 0.36 `popup.rs`), and the open state has to live in
    // `facet_col` so the funnel knows which column it belongs to. So the
    // click-outside close is handled below, by hand, which also lets it
    // exclude the funnel itself: otherwise the click that closes the popup
    // would immediately be read as a click that reopens it.
    let popup_response = egui::Popup::from_response(anchor)
        .id(ui.make_persistent_id(("octa_facet_popup", col_idx)))
        .open(true)
        .align(egui::RectAlign::BOTTOM_START)
        .show(|ui| {
            ui.set_min_width(240.0);
            ui.set_max_width(340.0);
            ui.label(egui::RichText::new(crate::i18n::t("facet.title")).strong());

            crate::ui::control_row::control_row(ui, |ui| {
                if ui
                    .selectable_label(
                        !state.facet_shapes_mode,
                        crate::i18n::t("facet.mode_values"),
                    )
                    .on_hover_text(crate::i18n::t("facet.mode_values_hint"))
                    .clicked()
                {
                    state.facet_shapes_mode = false;
                }
                if ui
                    .selectable_label(state.facet_shapes_mode, crate::i18n::t("facet.mode_shapes"))
                    .on_hover_text(crate::i18n::t("facet.mode_shapes_hint"))
                    .clicked()
                {
                    state.facet_shapes_mode = true;
                }
            });
            if state.facet_shapes_mode {
                draw_shape_detail_switch(ui, table, col_idx, state, &mut detail, interaction);
            }

            if state.facet_external {
                // The values are counted on the server over every row, so the
                // "only N rows loaded" warning applies to the shapes alone.
                if waiting.is_some() {
                    crate::ui::control_row::control_row(ui, |ui| {
                        ui.spinner();
                        ui.weak(crate::i18n::t(external_key(state, "facet_counting")));
                    });
                } else {
                    match &state.facet_external_note {
                        Some(Ok(note)) => {
                            ui.weak(note);
                        }
                        Some(Err(e)) => crate::ui::message::selectable_message(
                            ui,
                            ui.visuals().error_fg_color,
                            e,
                        ),
                        None => {}
                    }
                }
                if state.facet_shapes_mode {
                    ui.weak(crate::i18n::t("dbview.facet_shapes_loaded").replace(
                        "{loaded}",
                        &crate::ui::status_bar::format_number(table.row_count()),
                    ));
                }
            } else if let Some((loaded, known_total)) = table.partial_note() {
                crate::ui::message::partial_note(ui, loaded, known_total);
            }

            // Shapes are never truncated to a top N, so their own list is
            // "more than the mixed-shapes ceiling" rather than "more than
            // fit on screen": the same number that decides Consistent vs
            // Mixed in the Quality Report is what makes a shape list worth
            // searching instead of just reading.
            let show_search = if state.facet_shapes_mode {
                state.facet_shape_rows.len() > crate::data::shapes::MIXED_MAX_SHAPES
            } else {
                // A search lists every match, so nothing is hidden any more:
                // the box must stay while it holds text, or it vanishes after
                // the first keystroke.
                hidden > 0 || !state.facet_search.is_empty()
            };
            if show_search {
                ui.add(
                    egui::TextEdit::singleline(&mut state.facet_search)
                        .hint_text(crate::i18n::t("facet.search_hint"))
                        .desired_width(f32::INFINITY),
                )
                .on_hover_text(crate::i18n::t("facet.search_hint"));
                // How many the top N leaves out; a search lists every match.
                if !state.facet_shapes_mode && hidden > 0 && state.facet_search.trim().is_empty() {
                    let more = if state.facet_external {
                        external_key(state, "facet_more")
                    } else {
                        "facet.more_values"
                    };
                    ui.weak(crate::i18n::t(more).replace("{count}", &hidden.to_string()));
                }
            }

            ui.horizontal(|ui| {
                if ui
                    .small_button(crate::i18n::t("facet.select_all"))
                    .on_hover_text(crate::i18n::t("facet.select_all_hint"))
                    .clicked()
                {
                    if state.facet_shapes_mode {
                        for (s, _, _) in &visible_shapes {
                            state.facet_shape_ticked.insert(s.clone());
                        }
                    } else {
                        for (v, _) in &visible {
                            state.facet_ticked.insert(v.clone());
                        }
                    }
                }
                if ui
                    .small_button(crate::i18n::t("facet.select_none"))
                    .on_hover_text(crate::i18n::t("facet.select_none_hint"))
                    .clicked()
                {
                    if state.facet_shapes_mode {
                        for (s, _, _) in &visible_shapes {
                            state.facet_shape_ticked.remove(s);
                        }
                    } else {
                        for (v, _) in &visible {
                            state.facet_ticked.remove(v);
                        }
                    }
                }
            });
            ui.separator();

            let list_empty = if state.facet_shapes_mode {
                visible_shapes.is_empty()
            } else {
                visible.is_empty()
            };
            if list_empty && waiting.is_none() {
                ui.weak(crate::i18n::t("facet.no_values"));
            }
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    if state.facet_shapes_mode {
                        for (shape, count, example) in &visible_shapes {
                            let mut on = state.facet_shape_ticked.contains(shape);
                            let label = format!(
                                "{shape}  ({count})  {} {example}",
                                crate::i18n::t("facet.shape_example")
                            );
                            if ui
                                .checkbox(&mut on, label)
                                .on_hover_text(crate::i18n::t("facet.shape_row_hint"))
                                .changed()
                            {
                                if on {
                                    state.facet_shape_ticked.insert(shape.clone());
                                } else {
                                    state.facet_shape_ticked.remove(shape);
                                }
                            }
                        }
                    } else {
                        for (value, count) in &visible {
                            let mut on = state.facet_ticked.contains(value);
                            let label = format!("{value}  ({count})");
                            if ui.checkbox(&mut on, label).changed() {
                                if on {
                                    state.facet_ticked.insert(value.clone());
                                } else {
                                    state.facet_ticked.remove(value);
                                }
                            }
                        }
                    }
                });

            ui.separator();
            crate::ui::control_row::control_line(ui, |ui| {
                // Not before the server's first answer: the ticks are seeded
                // from it, so until then they belong to the last popup.
                // Nor after a refusal: without the column's distinct count,
                // "everything ticked" cannot be told from a real filter.
                let refused = matches!(state.facet_external_note, Some(Err(_)));
                if ui
                    .add_enabled(
                        !state.facet_needs_seed && !refused,
                        egui::Button::new(crate::i18n::t("facet.apply")),
                    )
                    .on_hover_text(crate::i18n::t("facet.apply_hint"))
                    .on_disabled_hover_text(crate::i18n::t(external_key(
                        state,
                        if refused {
                            "facet_failed"
                        } else {
                            "facet_counting"
                        },
                    )))
                    .clicked()
                {
                    apply = true;
                }
                if ui
                    .button(crate::i18n::t("facet.clear"))
                    .on_hover_text(crate::i18n::t("facet.clear_hint"))
                    .clicked()
                {
                    clear = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(crate::i18n::t("facet.cancel"))
                        .on_hover_text(crate::i18n::t("facet.cancel_hint"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        });

    // Click anywhere that is neither the popup nor its funnel: close, the
    // way every other popup in the app behaves.
    if let Some(inner) = popup_response.as_ref() {
        let clicked = ui.input(|i| i.pointer.any_click());
        if clicked
            && let Some(pos) = ui.ctx().pointer_interact_pos()
            && !inner.response.rect.contains(pos)
            && !anchor.rect.contains(pos)
        {
            close = true;
        }
    }

    if apply && state.facet_shapes_mode {
        // Every shape ticked keeps every value. On a database tab the values
        // with a shape come from the loaded rows only, so that list must not
        // become a filter that drops every row not loaded.
        let all = state.facet_shape_ticked.len() >= state.facet_shape_rows.len();
        let allowed = if all {
            std::collections::HashSet::new()
        } else {
            crate::data::shapes::values_with_shapes(
                table,
                col_idx,
                &state.facet_shape_ticked,
                detail,
            )
        };
        interaction.facet_result = Some(super::facet_result(col_idx, allowed, state.facet_unique));
        close = true;
    } else if apply {
        // Measured against the column's true distinct count, not the rows on
        // screen: ticking everything in a truncated list of fifty is still a
        // real filter when the column holds nine hundred values.
        interaction.facet_result = Some(super::facet_result(
            col_idx,
            state.facet_ticked.clone(),
            state.facet_unique,
        ));
        close = true;
    }
    if clear {
        interaction.facet_result = Some(super::FacetPopupResult {
            col: col_idx,
            allowed: std::collections::HashSet::new(),
            cleared: true,
        });
        close = true;
    }
    if close {
        state.facet_col = None;
    }
}

/// The columns a right-click acts on: every selected column when the clicked
/// one is among several selected, otherwise just the clicked one.
pub(super) fn clicked_columns(state: &TableViewState, col_idx: usize) -> Vec<usize> {
    if state.selected_cols.contains(&col_idx) && state.selected_cols.len() > 1 {
        let mut cols: Vec<usize> = state.selected_cols.iter().copied().collect();
        cols.sort_unstable();
        cols
    } else {
        vec![col_idx]
    }
}

/// The right-click delete entry's label: it deletes at once, so it says
/// whether that is one column or the whole selection.
pub(super) fn delete_label(cols: &[usize]) -> &'static str {
    if cols.len() > 1 {
        "toolbar.delete_selected_columns"
    } else {
        "toolbar.delete_column"
    }
}

/// A column or row move entry: always shown, greyed when the tab is
/// read-only or the column is already at the edge (`at_edge`, with the
/// `greyed.*` key `edge_key` saying so).
pub(super) fn move_entry(
    ui: &mut Ui,
    label_key: &str,
    readonly: bool,
    at_edge: bool,
    edge_key: &str,
) -> bool {
    let why = if readonly {
        Some(crate::i18n::t("context_menu.header_row_readonly"))
    } else if at_edge {
        Some(crate::i18n::t(edge_key))
    } else {
        None
    };
    let resp = ui.add_enabled(why.is_none(), egui::Button::new(crate::i18n::t(label_key)));
    match why {
        None => resp.clicked(),
        Some(why) => {
            resp.on_disabled_hover_text(why);
            false
        }
    }
}

/// The i18n key for the external value list's `name` text: `largefile.*`
/// when the values come from a large-file tab's file, `dbview.*` from a
/// database. Both sections hold the same names.
fn external_key(state: &TableViewState, name: &str) -> &'static str {
    match (state.facet_from_file, name) {
        (true, "facet_counting") => "largefile.facet_counting",
        (true, "facet_more") => "largefile.facet_more",
        (true, _) => "largefile.facet_failed",
        (false, "facet_counting") => "dbview.facet_counting",
        (false, "facet_more") => "dbview.facet_more",
        (false, _) => "dbview.facet_failed",
    }
}
