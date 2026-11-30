use crate::app::state::{NavDir, TabState};
use octa::data::MarkdownLayout;
use octa::data::search::RowMatcher;

use std::borrow::Cow;

use eframe::egui;
use egui::{Color32, RichText};

/// Translucent highlight backgrounds for Markdown search matches. Fixed rather
/// than theme-derived because the Markdown renderer works from `ui.visuals()`
/// and isn't handed a `ThemeMode`; these read acceptably on light and dark.
const MD_HL_NORMAL: Color32 = Color32::from_rgba_premultiplied(150, 130, 0, 90);
const MD_HL_ACTIVE: Color32 = Color32::from_rgba_premultiplied(170, 100, 0, 150);

/// Apply the Markdown search highlight to an already-built inline `LayoutJob`.
/// `full_text` must equal the job's concatenated text (matching byte offsets).
fn highlight_md_job(
    job: &mut egui::text::LayoutJob,
    full_text: &str,
    hl: Option<&(RowMatcher, Color32)>,
) {
    if let Some((matcher, bg)) = hl {
        let ranges = matcher.find_ranges(full_text);
        crate::ui::search_highlight::apply_highlight(job, &ranges, None, *bg, *bg);
    }
}

/// Cheap content hash so we can invalidate `tab.markdown_render_cache` only
/// when the buffer actually changes. Uses `DefaultHasher` for simplicity -
/// collisions are harmless (worst case is one stale render before the next
/// keystroke triggers another rebuild).
fn content_hash(s: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Render the Markdown view with a Preview / Split / Edit segmented toggle.
/// In Split mode the left pane is a TextEdit bound to `tab.raw_content`;
/// edits are reflected in the right-pane preview every frame.
pub fn render_markdown_view(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    readonly: bool,
    tab_size: usize,
) {
    let Some(content_owned) = tab.raw_content.clone() else {
        ui.centered_and_justified(|ui| {
            ui.label(
                RichText::new(octa::i18n::t("view.md_na"))
                    .size(16.0)
                    .color(ui.visuals().weak_text_color()),
            );
        });
        return;
    };

    // Layout toggle bar (Preview / Split / Edit). The icons are picked from
    // NotoEmoji-Regular (bundled by epaint_default_fonts) so they render
    // reliably; the size bump pulls the supplementary-plane emoji up so it
    // doesn't disappear next to the body text. Previous picks (U+21CB and
    // U+270E) lived in Unicode blocks that the bundled font set doesn't cover
    // and rendered as tofu squares.
    octa::ui::control_row::control_line(ui, |ui| {
        let mut layout = tab.markdown_layout;
        // Match the toggle-button text size so the row reads as one block
        // instead of "tiny label + huge buttons".
        ui.label(RichText::new(octa::i18n::t("view.md_layout")).size(15.0));
        ui.selectable_value(
            &mut layout,
            MarkdownLayout::Preview,
            RichText::new(format!("\u{1f441} {}", octa::i18n::t("view.md_preview"))).size(15.0),
        );
        ui.selectable_value(
            &mut layout,
            MarkdownLayout::Split,
            RichText::new(format!("\u{1f500} {}", octa::i18n::t("view.md_split"))).size(15.0),
        );
        ui.selectable_value(
            &mut layout,
            MarkdownLayout::Edit,
            RichText::new(format!("\u{1f4dd} {}", octa::i18n::t("view.md_edit"))).size(15.0),
        );
        if layout != tab.markdown_layout {
            tab.markdown_layout = layout;
        }
    });
    ui.add_space(4.0);

    // Highlight search (always on for this text view): match ranges over the
    // source, the toolbar count, and a pending next/previous jump for the
    // editor pane. The preview pane highlights occurrences via render_pulldown.
    let matcher = tab.highlight_matcher();
    let match_ranges: Vec<std::ops::Range<usize>> = matcher
        .as_ref()
        .map(|m| m.find_ranges(&content_owned))
        .unwrap_or_default();
    tab.search_nav.match_count = match_ranges.len();
    if tab.search_nav.current >= match_ranges.len() {
        tab.search_nav.current = 0;
    }
    let jump_dir = tab.search_nav.pending_jump.take();
    if let Some(dir) = jump_dir
        && !match_ranges.is_empty()
    {
        let n = match_ranges.len();
        tab.search_nav.current = match dir {
            NavDir::Next => (tab.search_nav.current + 1) % n,
            NavDir::Prev => (tab.search_nav.current + n - 1) % n,
        };
    }
    let current_range: Option<std::ops::Range<usize>> =
        match_ranges.get(tab.search_nav.current).cloned();
    let editor_search = EditorSearch {
        ranges: &match_ranges,
        current: current_range.as_ref(),
        do_scroll: jump_dir.is_some() && current_range.is_some(),
    };
    let preview_hl: Option<(RowMatcher, Color32)> = matcher.map(|m| (m, MD_HL_NORMAL));

    match tab.markdown_layout {
        MarkdownLayout::Preview => {
            render_preview_pane(ui, tab, &content_owned, preview_hl.as_ref());
        }
        MarkdownLayout::Edit => {
            render_editor_pane(
                ui,
                tab,
                readonly,
                tab_size,
                ui.available_width(),
                &editor_search,
            );
        }
        MarkdownLayout::Split => {
            // 50/50 split. The left SidePanel hosts the editor; the central
            // area receives the rendered preview.
            let editor_width = (ui.available_width() * 0.5).max(200.0);
            egui::Panel::left("md_editor_pane")
                .resizable(true)
                .min_size(150.0)
                .default_size(editor_width)
                .show(ui, |ui| {
                    render_editor_pane(
                        ui,
                        tab,
                        readonly,
                        tab_size,
                        ui.available_width(),
                        &editor_search,
                    );
                });
            render_preview_pane(
                ui,
                tab,
                &tab.raw_content.clone().unwrap_or_default(),
                preview_hl.as_ref(),
            );
        }
    }
}

/// Highlight-search data threaded into the Markdown editor pane: byte ranges of
/// every match, the current (navigated) match, and whether a jump is pending.
struct EditorSearch<'a> {
    ranges: &'a [std::ops::Range<usize>],
    current: Option<&'a std::ops::Range<usize>>,
    do_scroll: bool,
}

fn render_editor_pane(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    readonly: bool,
    tab_size: usize,
    _width: f32,
    search: &EditorSearch<'_>,
) {
    let tab_id = tab.id;
    let Some(buffer) = tab.raw_content.as_mut() else {
        return;
    };

    // Line-number gutter, mirroring the Raw view editor
    // (`raw_text::render_raw_view`). Only the column is reserved here; the
    // numbers are painted afterwards from the laid-out galley, so a line that
    // wraps onto several rows still gets exactly one number. Theme colours come
    // from the active visuals so we needn't thread `theme_mode` through every
    // caller.
    let line_count = buffer.lines().count().max(1);
    let line_num_width = super::text_ops::line_number_gutter_width(line_count);
    let mono_font = egui::FontId::new(13.0, egui::FontFamily::Monospace);
    let mono_font_gutter = mono_font.clone();
    let muted = ui.visuals().weak_text_color();
    let border = ui.visuals().window_stroke().color;

    // The editor **wraps** at the pane width. It used to lay out unwrapped and
    // lean on a horizontal scrollbar, which meant that narrowing the pane (the
    // split view, or opening the sidebar next to it) pushed text out of sight
    // instead of moving it to the next row.
    let response = egui::ScrollArea::vertical()
        .id_salt("markdown_editor_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let (gutter, _) =
                    ui.allocate_exact_size(egui::vec2(line_num_width, 0.0), egui::Sense::hover());
                ui.add_space(2.0);
                let sep_rect = egui::Rect::from_min_size(
                    ui.cursor().left_top(),
                    egui::vec2(1.0, ui.available_height()),
                );
                ui.painter().rect_filled(sep_rect, 0.0, border);
                ui.add_space(4.0);
                // `lock_focus(true)` keeps Tab inside the editor (it would
                // otherwise move focus to the next widget); we then expand any
                // literal \t egui inserts into `tab_size` spaces, matching the
                // Raw view editor (`raw_text::render_raw_view`).
                let ed_ranges = search.ranges.to_vec();
                let ed_current = search.current.cloned();
                let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, w: f32| {
                    let mut job = egui::text::LayoutJob::simple(
                        text.as_str().to_owned(),
                        egui::FontId::new(13.0, egui::FontFamily::Monospace),
                        ui.visuals().text_color(),
                        w,
                    );
                    job.wrap.max_width = w;
                    crate::ui::search_highlight::apply_highlight(
                        &mut job,
                        &ed_ranges,
                        ed_current.as_ref(),
                        MD_HL_NORMAL,
                        MD_HL_ACTIVE,
                    );
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                // Per tab: tiled tabs each draw an editor.
                let editor_id = egui::Id::new(("markdown_editor", tab_id));
                let multi = super::multi_cursor::MultiCursor::before(
                    ui,
                    editor_id,
                    buffer,
                    &" ".repeat(tab_size),
                    !readonly,
                );
                let filter = super::multi_cursor::event_filter(ui.ctx(), editor_id);
                let mut output = egui::TextEdit::multiline(buffer)
                    .id(editor_id)
                    .font(mono_font)
                    .desired_width(f32::INFINITY)
                    .desired_rows(20)
                    .event_filter(filter)
                    .interactive(!readonly)
                    .layouter(&mut layouter)
                    .show(ui);
                multi.after(ui, &mut output);

                super::text_ops::paint_wrapped_line_numbers(
                    ui,
                    &output.galley,
                    output.galley_pos,
                    gutter.right(),
                    mono_font_gutter,
                    muted,
                );

                // Follow a selection dragged past the edge of the pane, so it is
                // not capped at the lines currently on screen.
                super::text_ops::autoscroll_while_selecting(ui, &output.response);

                // Turn the literal \t egui inserts for Tab into spaces.
                // Skipped under read-only since `interactive(false)` blocks
                // new insertions.
                let had_tabs = !readonly
                    && super::text_ops::expand_tabs_to_spaces(
                        ui.ctx(),
                        buffer,
                        &mut output,
                        tab_size,
                    );

                // Highlight-search jump: place the cursor on the current match
                // and scroll it into view.
                if search.do_scroll
                    && let Some(r) = search.current
                {
                    let start_chars = buffer[..r.start].chars().count();
                    let end_chars = buffer[..r.end].chars().count();
                    let ccur_start = egui::text::CCursor::new(start_chars);
                    let ccur_end = egui::text::CCursor::new(end_chars);
                    output
                        .state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(ccur_start, ccur_end)));
                    output.state.clone().store(ui.ctx(), output.response.id);
                    let crect = output.galley.pos_from_cursor(ccur_start);
                    let screen = crect.translate(output.galley_pos.to_vec2());
                    ui.scroll_to_rect(screen, Some(egui::Align::Center));
                    output.response.request_focus();
                }
                (output.response, had_tabs)
            })
            .inner
        })
        .inner;
    let (response, had_tabs) = response;
    if (response.changed() || had_tabs) && !readonly {
        tab.raw_content_modified = true;
        tab.markdown_render_cache = None;
    }
}

fn render_preview_pane(
    ui: &mut egui::Ui,
    tab: &mut TabState,
    raw_content: &str,
    hl: Option<&(RowMatcher, Color32)>,
) {
    // CRLF normalization for consistent line handling - pulldown_cmark
    // accepts both, but `\r`-only line endings interact poorly with our
    // event-driven renderer's break heuristics.
    let raw_normalized = if raw_content.contains('\r') {
        raw_content.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw_content.to_string()
    };
    let hash = content_hash(&raw_normalized);
    if !matches!(&tab.markdown_render_cache, Some((h, _)) if *h == hash) {
        // Even though we no longer pre-render to HTML-translated CommonMark,
        // keep the cache pointer fresh so other code (e.g. raw editor change
        // handler) can still invalidate it.
        tab.markdown_render_cache = Some((hash, raw_normalized.clone()));
    }

    let bg_response = ui.interact(
        ui.available_rect_before_wrap(),
        ui.id().with("markdown_bg"),
        egui::Sense::click(),
    );
    let raw_for_copy = raw_content.to_string();
    bg_response.context_menu(|ui| {
        if ui.button(octa::i18n::t("view.md_copy")).clicked() {
            ui.ctx().copy_text(raw_for_copy.clone());
            ui.close();
        }
    });

    let pending_offset = tab.markdown_scroll_target.take();
    let mut scroll_area = egui::ScrollArea::both()
        .id_salt("markdown_scroll")
        .auto_shrink([false, false]);
    if let Some(offset) = pending_offset {
        scroll_area = scroll_area.vertical_scroll_offset(offset);
    }
    scroll_area.show(ui, |ui| {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.vertical(|ui| {
                // The document follows the pane, however wide: a fixed reading
                // cap (it was 900 pt) stopped tables growing with the window
                // and wrapped their cells instead.
                ui.set_max_width(ui.available_width().max(200.0));
                render_pulldown(ui, &raw_normalized, hl);
            });
        });
    });
}

/// Vertical rhythm of the rendered preview, in points. Rendered prose needs
/// visibly more air than a dense data grid; the old uniform 4-6px let headings,
/// paragraphs and lists run into each other.
const GAP_PARAGRAPH: f32 = 10.0;
/// Space above a heading. Much larger than the gap below it, so a heading
/// visually belongs to the section it introduces.
const GAP_BEFORE_HEADING: f32 = 16.0;
const GAP_AFTER_HEADING: f32 = 8.0;
/// Space after a self-contained block (code, table, quote, rule).
const GAP_BLOCK: f32 = 12.0;
/// Space between list items (on top of the global item spacing).
const GAP_LIST_ITEM: f32 = 2.0;
/// Line height as a multiple of the font size. Body prose gets generous
/// leading; headings are usually one line, so they stay tighter.
const LEADING_BODY: f32 = 1.5;
const LEADING_HEADING: f32 = 1.25;
/// Width reserved for a list marker on a continuation paragraph, so its text
/// lines up with the bulleted first paragraph of the same item.
// ponytail: one width for every marker; long ordered markers ("10. ") drift a
// few px. Measure the galley if that ever shows up in a real document.
const LIST_MARKER_WIDTH: f32 = 14.0;

/// Custom markdown renderer using `pulldown_cmark`. `**bold**` runs use the
/// bundled `FontFamily::Name("bold")` family (registered in `apply_fonts`)
/// instead of egui's color-only `RichText::strong()`.
pub(crate) fn render_pulldown(ui: &mut egui::Ui, src: &str, hl: Option<&(RowMatcher, Color32)>) {
    render_pulldown_shown(ui, src, hl, |code| Cow::Borrowed(code));
}

/// How the text of a code block is put on screen. The Copy button hands out
/// the text itself, whatever this makes of it.
pub(crate) type ShowCode = for<'a> fn(&'a str) -> Cow<'a, str>;

/// [`render_pulldown`] with a say in how code blocks are drawn: the Assistant
/// swaps characters the bundled fonts lack, which must not reach the clipboard.
pub(crate) fn render_pulldown_shown(
    ui: &mut egui::Ui,
    src: &str,
    hl: Option<&(RowMatcher, Color32)>,
    show_code: ShowCode,
) {
    let bold_body = false;
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    let parser = Parser::new_ext(src, opts);
    // Follow the app's body text size, so the font-size setting and Ctrl+Plus
    // zoom reach the preview (both feed `TextStyle::Body`).
    let body_size = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .map(|f| f.size)
        .unwrap_or(13.0);
    let mut state = InlineState::default();

    // Buffer pending inline runs for the current block. Flushed when the
    // block closes (paragraph/heading/list-item end).
    let mut buf: Vec<(String, RunStyle)> = Vec::new();
    let mut block_kind = BlockKind::Paragraph;
    let mut list_stack: Vec<ListInfo> = Vec::new();
    let mut code_block_buf = String::new();
    let mut code_block_lang = String::new();
    // Table state. When `Some`, inline events (`Text`, `Code`, ...) route into
    // the active cell's buffer instead of the outer block buffer. Reset on
    // `TagEnd::Table` after rendering.
    let mut table: Option<TableState> = None;
    let mut table_counter: u64 = 0;
    // An open list item that still owes its bullet. A *loose* list wraps each
    // item's text in a paragraph, so the bullet is drawn by whichever flush
    // comes first - and only once, so a second paragraph in the same item keeps
    // the indent without sprouting a second bullet.
    let mut bullet_pending = false;
    // Open block quotes. A quote wraps its text in a paragraph exactly like a
    // loose list item does, so without this the paragraph would flush as
    // ordinary prose and the quote's frame would never be drawn.
    let mut quote_depth = 0usize;
    // Whether anything has been rendered yet, so the first heading in a
    // document does not get a leading gap.
    let mut any_block = false;
    let ctx = BlockCtx {
        body_size,
        bold_body,
        hl,
        show_code,
    };

    for event in parser {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    // A paragraph inside a list item *is* that item's text
                    // (that is what makes a list "loose"), and a paragraph
                    // inside a quote is the quote's text. Either way the
                    // enclosing block's styling has to survive.
                    block_kind = if !list_stack.is_empty() {
                        BlockKind::ListItem
                    } else if quote_depth > 0 {
                        BlockKind::Quote
                    } else {
                        BlockKind::Paragraph
                    };
                }
                Tag::Heading { level, .. } => {
                    if any_block {
                        ui.add_space(GAP_BEFORE_HEADING);
                    }
                    block_kind = BlockKind::Heading(heading_level_u8(level));
                }
                Tag::BlockQuote(_) => {
                    quote_depth += 1;
                    block_kind = BlockKind::Quote;
                }
                Tag::CodeBlock(kind) => {
                    block_kind = BlockKind::CodeBlock;
                    code_block_buf.clear();
                    code_block_lang = match &kind {
                        pulldown_cmark::CodeBlockKind::Fenced(info) => {
                            info.split_whitespace().next().unwrap_or("").to_string()
                        }
                        pulldown_cmark::CodeBlockKind::Indented => String::new(),
                    };
                }
                Tag::List(start) => {
                    // A tight parent item's text is still buffered when its
                    // nested list opens; flush it as the parent item so the
                    // nested entries don't absorb it.
                    flush_block(
                        ui,
                        &mut buf,
                        block_kind,
                        &list_stack,
                        std::mem::take(&mut bullet_pending),
                        &ctx,
                    );
                    list_stack.push(ListInfo {
                        ordered: start.is_some(),
                        next_num: start.unwrap_or(1),
                    });
                }
                Tag::Item => {
                    block_kind = BlockKind::ListItem;
                    bullet_pending = true;
                }
                Tag::Emphasis => state.italic = true,
                Tag::Strong => state.strong = true,
                Tag::Strikethrough => state.strikethrough = true,
                Tag::Link { dest_url, .. } => {
                    state.link = Some(dest_url.to_string());
                }
                Tag::Table(alignments) => {
                    table = Some(TableState {
                        alignments,
                        header: Vec::new(),
                        rows: Vec::new(),
                        current_row: Vec::new(),
                        current_cell: Vec::new(),
                        in_header: false,
                    });
                }
                Tag::TableHead => {
                    if let Some(t) = table.as_mut() {
                        t.in_header = true;
                        t.current_row.clear();
                    }
                }
                Tag::TableRow => {
                    if let Some(t) = table.as_mut() {
                        t.current_row.clear();
                    }
                }
                Tag::TableCell => {
                    if let Some(t) = table.as_mut() {
                        t.current_cell.clear();
                    }
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    let in_list = !list_stack.is_empty();
                    flush_block(
                        ui,
                        &mut buf,
                        block_kind,
                        &list_stack,
                        std::mem::take(&mut bullet_pending),
                        &ctx,
                    );
                    // Items get their gap from `TagEnd::Item`, so a loose
                    // list's paragraphs must not add a second one.
                    if !in_list {
                        ui.add_space(GAP_PARAGRAPH);
                    }
                    any_block = true;
                }
                TagEnd::Heading(_) => {
                    flush_block(ui, &mut buf, block_kind, &list_stack, false, &ctx);
                    ui.add_space(GAP_AFTER_HEADING);
                    block_kind = BlockKind::Paragraph;
                    any_block = true;
                }
                TagEnd::BlockQuote(_) => {
                    flush_block(ui, &mut buf, block_kind, &list_stack, false, &ctx);
                    quote_depth = quote_depth.saturating_sub(1);
                    ui.add_space(GAP_BLOCK);
                    block_kind = BlockKind::Paragraph;
                    any_block = true;
                }
                TagEnd::CodeBlock => {
                    if code_block_lang.eq_ignore_ascii_case("mermaid") {
                        render_mermaid_block(ui, &code_block_buf, &code_block_lang, &ctx);
                    } else {
                        render_code_block(ui, &code_block_buf, &code_block_lang, &ctx);
                    }
                    code_block_buf.clear();
                    ui.add_space(GAP_BLOCK);
                    block_kind = BlockKind::Paragraph;
                    any_block = true;
                }
                TagEnd::List(_) => {
                    list_stack.pop();
                }
                TagEnd::Item => {
                    flush_block(
                        ui,
                        &mut buf,
                        BlockKind::ListItem,
                        &list_stack,
                        std::mem::take(&mut bullet_pending),
                        &ctx,
                    );
                    ui.add_space(GAP_LIST_ITEM);
                    if let Some(top) = list_stack.last_mut() {
                        top.next_num += 1;
                    }
                    any_block = true;
                }
                TagEnd::Emphasis => state.italic = false,
                TagEnd::Strong => state.strong = false,
                TagEnd::Strikethrough => state.strikethrough = false,
                TagEnd::Link => state.link = None,
                TagEnd::TableCell => {
                    if let Some(t) = table.as_mut() {
                        let cell = std::mem::take(&mut t.current_cell);
                        t.current_row.push(cell);
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = table.as_mut() {
                        t.header = std::mem::take(&mut t.current_row);
                        t.in_header = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = table.as_mut()
                        && !t.in_header
                    {
                        let row = std::mem::take(&mut t.current_row);
                        t.rows.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = table.take() {
                        table_counter += 1;
                        render_table(ui, &t, body_size, table_counter);
                        ui.add_space(GAP_BLOCK);
                        any_block = true;
                    }
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some(t) = table.as_mut() {
                    t.current_cell.push((text.into_string(), state.style()));
                } else if matches!(block_kind, BlockKind::CodeBlock) {
                    code_block_buf.push_str(&text);
                } else {
                    buf.push((text.into_string(), state.style()));
                }
            }
            Event::Code(text) => {
                let mut s = state.style();
                s.code = true;
                if let Some(t) = table.as_mut() {
                    t.current_cell.push((text.into_string(), s));
                } else {
                    buf.push((text.into_string(), s));
                }
            }
            Event::SoftBreak => {
                if let Some(t) = table.as_mut() {
                    t.current_cell.push((" ".to_string(), state.style()));
                } else {
                    buf.push((" ".to_string(), state.style()));
                }
            }
            Event::HardBreak => {
                if let Some(t) = table.as_mut() {
                    t.current_cell.push(("\n".to_string(), state.style()));
                } else {
                    buf.push(("\n".to_string(), state.style()));
                }
            }
            Event::Rule => {
                flush_block(
                    ui,
                    &mut buf,
                    block_kind,
                    &list_stack,
                    std::mem::take(&mut bullet_pending),
                    &ctx,
                );
                ui.separator();
                ui.add_space(GAP_BLOCK);
                any_block = true;
            }
            _ => {}
        }
    }
    flush_block(ui, &mut buf, block_kind, &list_stack, bullet_pending, &ctx);
}

#[derive(Default, Clone)]
struct InlineState {
    italic: bool,
    strong: bool,
    strikethrough: bool,
    link: Option<String>,
}

impl InlineState {
    fn style(&self) -> RunStyle {
        RunStyle {
            italic: self.italic,
            strong: self.strong,
            strikethrough: self.strikethrough,
            code: false,
            link: self.link.clone(),
        }
    }
}

#[derive(Default, Clone)]
struct RunStyle {
    italic: bool,
    strong: bool,
    strikethrough: bool,
    code: bool,
    link: Option<String>,
}

#[derive(Clone, Copy)]
enum BlockKind {
    Paragraph,
    Heading(u8),
    Quote,
    CodeBlock,
    ListItem,
}

struct ListInfo {
    ordered: bool,
    next_num: u64,
}

fn heading_level_u8(level: pulldown_cmark::HeadingLevel) -> u8 {
    use pulldown_cmark::HeadingLevel as H;
    match level {
        H::H1 => 1,
        H::H2 => 2,
        H::H3 => 3,
        H::H4 => 4,
        H::H5 => 5,
        H::H6 => 6,
    }
}

/// Constant per-render settings threaded through the block renderers, so their
/// signatures stay short (same trick as `TableLayoutCtx`).
struct BlockCtx<'a> {
    body_size: f32,
    bold_body: bool,
    hl: Option<&'a (RowMatcher, Color32)>,
    show_code: ShowCode,
}

/// Render one buffered block. `bullet` says whether a list item still owes its
/// marker (false for the second paragraph of the same item, which only wants the
/// indent).
fn flush_block(
    ui: &mut egui::Ui,
    buf: &mut Vec<(String, RunStyle)>,
    kind: BlockKind,
    list_stack: &[ListInfo],
    bullet: bool,
    ctx: &BlockCtx<'_>,
) {
    let (body_size, bold_body, hl) = (ctx.body_size, ctx.bold_body, ctx.hl);
    if buf.is_empty() {
        return;
    }
    let runs = std::mem::take(buf);

    match kind {
        BlockKind::Heading(level) => {
            let size = match level {
                1 => body_size * 1.8,
                2 => body_size * 1.5,
                3 => body_size * 1.3,
                4 => body_size * 1.15,
                _ => body_size * 1.05,
            };
            render_runs(
                ui,
                &runs,
                size,
                /* force_bold */ true,
                LEADING_HEADING,
                hl,
            );
            // A rule under the top two levels, the way rendered docs usually
            // separate major sections.
            if level <= 2 {
                ui.add_space(2.0);
                ui.separator();
            }
        }
        BlockKind::Paragraph => {
            render_runs(ui, &runs, body_size, bold_body, LEADING_BODY, hl);
        }
        BlockKind::Quote => {
            // A tinted block reads as a quote at any height; the previous single
            // "|" glyph stayed one line tall however long the quote was.
            egui::Frame::new()
                .fill(ui.visuals().faint_bg_color)
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    render_runs(ui, &runs, body_size, bold_body, LEADING_BODY, hl);
                });
        }
        BlockKind::ListItem => {
            ui.horizontal_top(|ui| {
                let depth = list_stack.len().saturating_sub(1);
                ui.add_space(8.0 + depth as f32 * 16.0);
                // The marker already ends in a space; egui's own item spacing
                // on top of that reads as a gap.
                ui.spacing_mut().item_spacing.x = 0.0;
                if bullet {
                    let marker = match list_stack.last() {
                        Some(li) if li.ordered => format!("{}. ", li.next_num),
                        _ => "\u{2022} ".to_string(),
                    };
                    let marker_family = if bold_body {
                        egui::FontFamily::Name(std::sync::Arc::from("bold"))
                    } else {
                        egui::FontFamily::Proportional
                    };
                    ui.label(
                        RichText::new(marker).font(egui::FontId::new(body_size, marker_family)),
                    );
                } else {
                    ui.add_space(LIST_MARKER_WIDTH);
                }
                // The text gets its own column, so wrapped lines hang under the
                // first character instead of running back under the bullet -
                // which is what a `Label` in a wrapping *horizontal* layout does
                // (egui puts every continuation row at the container's edge).
                ui.vertical(|ui| {
                    render_runs(ui, &runs, body_size, bold_body, LEADING_BODY, hl);
                });
            });
        }
        BlockKind::CodeBlock => { /* handled separately */ }
    }
}

/// Collect the char ranges covered by link runs, paired with their URL. Char
/// (not byte) ranges so they line up with `Galley::cursor_from_pos`, which
/// returns a char index.
fn link_spans(runs: &[(String, RunStyle)]) -> Vec<(std::ops::Range<usize>, String)> {
    let mut spans = Vec::new();
    let mut off = 0usize;
    for (text, style) in runs {
        let len = text.chars().count();
        if let Some(url) = &style.link {
            spans.push((off..off + len, url.clone()));
        }
        off += len;
    }
    spans
}

/// Given a laid-out galley for a styled label and the link spans within it,
/// show a pointer cursor over links and open the link under the pointer on
/// click. External URLs open in the system browser; in-document `#fragment`
/// targets are ignored (anchor scrolling is not implemented).
fn open_link_under_pointer(
    ui: &egui::Ui,
    resp: &egui::Response,
    galley: &egui::Galley,
    spans: &[(std::ops::Range<usize>, String)],
) {
    // `spans` are char ranges (see `link_spans_finds_char_ranges`), and egui
    // 0.35 hands back a `CharIndex`, so unwrap it into the same unit.
    let idx_at = |pos: egui::Pos2| galley.cursor_from_pos(pos - resp.rect.min).index.0;
    if let Some(hover) = resp.hover_pos()
        && spans.iter().any(|(r, _)| r.contains(&idx_at(hover)))
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let idx = idx_at(pos);
        if let Some((_, url)) = spans.iter().find(|(r, _)| r.contains(&idx))
            && !url.starts_with('#')
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
}

/// Build a `LayoutJob` from a list of styled runs and emit it as a wrapping
/// `Label`. Bold runs use the bundled `FontFamily::Name("bold")` family;
/// italics use egui's runtime skew; code uses Monospace + a tinted bg.
/// `force_bold` is set by headings and by callers that opted into bold body.
fn render_runs(
    ui: &mut egui::Ui,
    runs: &[(String, RunStyle)],
    size: f32,
    force_bold: bool,
    leading: f32,
    hl: Option<&(RowMatcher, Color32)>,
) {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();

    let body_color = ui.visuals().text_color();
    let link_color = ui.visuals().hyperlink_color;
    let bold_family = egui::FontFamily::Name(std::sync::Arc::from("bold"));

    for (text, style) in runs {
        let mut fmt = TextFormat::default();
        let want_bold = style.strong || force_bold;
        let family = if style.code {
            egui::FontFamily::Monospace
        } else if want_bold {
            bold_family.clone()
        } else {
            egui::FontFamily::Proportional
        };
        fmt.font_id = egui::FontId::new(size, family);
        fmt.line_height = Some(size * leading);
        fmt.color = if style.link.is_some() {
            link_color
        } else {
            body_color
        };
        fmt.italics = style.italic;
        if style.strikethrough {
            fmt.strikethrough = egui::Stroke::new(1.0_f32, body_color);
        }
        if style.link.is_some() {
            fmt.underline = egui::Stroke::new(1.0_f32, link_color);
        }
        if style.code {
            fmt.background = ui.visuals().code_bg_color;
            // Pad the tint out from the glyphs so inline code reads as a chip
            // rather than a smudge behind the letters.
            fmt.expand_bg = 2.0;
        }
        job.append(text, 0.0, fmt);
    }

    let full_text: String = runs.iter().map(|(t, _)| t.as_str()).collect();
    highlight_md_job(&mut job, &full_text, hl);

    let spans = link_spans(runs);
    if spans.is_empty() {
        ui.add(egui::Label::new(job).wrap());
    } else {
        // Lay the job out ourselves so click positions map onto the same galley.
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let resp = ui.add(egui::Label::new(galley.clone()).sense(egui::Sense::click()));
        open_link_under_pointer(ui, &resp, &galley, &spans);
    }
}

/// Buffered table being collected during pulldown_cmark event traversal.
/// Each cell is a `Vec<(String, RunStyle)>` - the same shape the inline-run
/// flusher already understands, so styling (bold, italic, code, links)
/// inside cells reuses the existing pipeline.
struct TableState {
    alignments: Vec<pulldown_cmark::Alignment>,
    header: Vec<Vec<(String, RunStyle)>>,
    rows: Vec<Vec<Vec<(String, RunStyle)>>>,
    /// Cells of the row currently being built. Becomes `header` on
    /// `TagEnd::TableHead` and gets pushed into `rows` on `TagEnd::TableRow`.
    current_row: Vec<Vec<(String, RunStyle)>>,
    /// Inline runs of the cell currently being built. Pushed into
    /// `current_row` on `TagEnd::TableCell`.
    current_cell: Vec<(String, RunStyle)>,
    /// True while we're between `Tag::TableHead` and its matching `TagEnd`.
    /// Used to keep the header row out of `rows`.
    in_header: bool,
}

/// Render a buffered markdown table.
///
/// Layout: outer `Frame` with a thin border, then manual rows of fixed-width
/// cells (no `egui::Grid` - Grid auto-sizes columns from widest content,
/// which on prose-heavy docs ends up with one column hogging the whole
/// width). The header row gets a faint bg tint and a divider underneath;
/// body rows zebra-stripe via per-row `Frame::fill`. Cells respect the
/// `:---:` / `:---` / `---:` alignment markers via `Label::halign`.
fn render_table(ui: &mut egui::Ui, table: &TableState, body_size: f32, table_id: u64) {
    let num_cols = table
        .header
        .len()
        .max(table.rows.iter().map(|r| r.len()).max().unwrap_or(0));
    if num_cols == 0 {
        return;
    }

    // Spread columns evenly across the available width, but cap the
    // shrink so very narrow tables don't squish below readability. Long
    // cells wrap inside their column via `Label::wrap()`.
    let avail = ui.available_width();
    let inner_pad = 8.0; // per-cell horizontal padding
    let usable = (avail - 8.0).max(120.0); // outer frame padding
    let col_width = ((usable / num_cols as f32) - inner_pad).max(60.0);

    let visuals = ui.visuals();
    let border = visuals.widgets.noninteractive.bg_stroke;
    // Distinct from the zebra stripe: both were `faint_bg_color`, which made the
    // header indistinguishable from every odd row.
    let header_bg = visuals.widgets.noninteractive.bg_fill;
    let stripe_bg = visuals.faint_bg_color;
    let body_bg = visuals.panel_fill;

    let outer = egui::Frame::new()
        .stroke(border)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(0));

    let ctx = TableLayoutCtx {
        alignments: &table.alignments,
        body_size,
        col_width,
        num_cols,
        table_id,
    };

    outer.show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

        // Header row.
        egui::Frame::new()
            .fill(header_bg)
            .inner_margin(egui::Margin::symmetric(4, 4))
            .show(ui, |ui| {
                render_table_row(ui, &table.header, &ctx, /* bold */ true, 0);
            });
        // Divider under the header.
        ui.add(egui::Separator::default().horizontal().spacing(0.0));

        // Body rows, zebra-striped.
        for (row_idx, row) in table.rows.iter().enumerate() {
            let fill = if row_idx % 2 == 0 { body_bg } else { stripe_bg };
            egui::Frame::new()
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(4, 4))
                .show(ui, |ui| {
                    render_table_row(ui, row, &ctx, /* bold */ false, row_idx + 1);
                });
        }
    });
}

/// Shared layout context for every row in a single table - keeps the
/// signature of `render_table_row` short.
struct TableLayoutCtx<'a> {
    alignments: &'a [pulldown_cmark::Alignment],
    body_size: f32,
    col_width: f32,
    num_cols: usize,
    table_id: u64,
}

fn render_table_row(
    ui: &mut egui::Ui,
    cells: &[Vec<(String, RunStyle)>],
    ctx: &TableLayoutCtx<'_>,
    bold: bool,
    row_idx: usize,
) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        for col_idx in 0..ctx.num_cols {
            let halign = match ctx.alignments.get(col_idx).copied() {
                Some(pulldown_cmark::Alignment::Center) => egui::Align::Center,
                Some(pulldown_cmark::Alignment::Right) => egui::Align::Max,
                _ => egui::Align::Min,
            };
            let empty: Vec<(String, RunStyle)> = Vec::new();
            let runs = cells.get(col_idx).unwrap_or(&empty);
            let cell_id = egui::Id::new((
                "md_table_cell",
                ctx.table_id,
                row_idx as u64,
                col_idx as u64,
            ));
            ui.push_id(cell_id, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ctx.col_width, 0.0),
                    egui::Layout::top_down(halign),
                    |ui| {
                        ui.set_min_width(ctx.col_width);
                        ui.set_max_width(ctx.col_width);
                        render_cell_runs(ui, runs, ctx.body_size, bold, halign, ctx.col_width);
                    },
                );
            });
        }
    });
}

/// Layout the inline runs of a single cell. Uses the same bold / italic /
/// code / link affordances `render_runs` does, but with a wrap width tied
/// to the cell column and a horizontal alignment from the `:---:` syntax.
fn render_cell_runs(
    ui: &mut egui::Ui,
    runs: &[(String, RunStyle)],
    size: f32,
    force_bold: bool,
    halign: egui::Align,
    max_width: f32,
) {
    use egui::text::{LayoutJob, TextFormat};

    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width;
    job.halign = halign;

    let body_color = ui.visuals().text_color();
    let link_color = ui.visuals().hyperlink_color;
    let bold_family = egui::FontFamily::Name(std::sync::Arc::from("bold"));

    for (text, style) in runs {
        let mut fmt = TextFormat::default();
        let want_bold = style.strong || force_bold;
        let family = if style.code {
            egui::FontFamily::Monospace
        } else if want_bold {
            bold_family.clone()
        } else {
            egui::FontFamily::Proportional
        };
        fmt.font_id = egui::FontId::new(size, family);
        fmt.color = if style.link.is_some() {
            link_color
        } else {
            body_color
        };
        fmt.italics = style.italic;
        if style.strikethrough {
            fmt.strikethrough = egui::Stroke::new(1.0_f32, body_color);
        }
        if style.link.is_some() {
            fmt.underline = egui::Stroke::new(1.0_f32, link_color);
        }
        if style.code {
            fmt.background = ui.visuals().code_bg_color;
            fmt.expand_bg = 2.0;
        }
        job.append(text, 0.0, fmt);
    }

    let spans = link_spans(runs);
    if spans.is_empty() {
        ui.add(egui::Label::new(job).halign(halign).wrap());
    } else {
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let resp = ui.add(egui::Label::new(galley.clone()).sense(egui::Sense::click()));
        open_link_under_pointer(ui, &resp, &galley, &spans);
    }
}

/// How long the Copy button of a code block says that it copied.
const COPIED_SECONDS: f64 = 2.0;

/// A code block, with a Copy button in its top right corner that copies the
/// code and nothing else, as on GitHub. The block is as wide as the document
/// and its text stops short of the button, so the button never covers code.
fn render_code_block(ui: &mut egui::Ui, content: &str, lang: &str, ctx: &BlockCtx<'_>) {
    let code = content.trim_end_matches('\n');
    let shown = (ctx.show_code)(code);
    let bg = ui.visuals().code_bg_color;
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;

    let copy = octa::i18n::t("chat.copy");
    let copied = octa::i18n::t("view.code_copied");
    let font = egui::TextStyle::Small.resolve(ui.style());
    let width_of = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    // Wide enough for both words, so the button does not change its size
    // under the pointer.
    let pad = ui.spacing().button_padding.x;
    let button = egui::vec2(
        width_of(&copy).max(width_of(&copied)) + 2.0 * pad,
        font.size + 8.0,
    );
    let lang_width = if lang.is_empty() {
        0.0
    } else {
        width_of(lang) + 6.0
    };
    let reserved = button.x + lang_width + 6.0;

    let block = egui::Frame::new()
        .fill(bg)
        .stroke(stroke)
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            let width = ui.available_width();
            if width.is_finite() {
                ui.set_min_width(width);
            }
            let mut job = egui::text::LayoutJob::single_section(
                shown.to_string(),
                egui::text::TextFormat {
                    font_id: egui::FontId::new(ctx.body_size, egui::FontFamily::Monospace),
                    color: ui.visuals().text_color(),
                    ..Default::default()
                },
            );
            highlight_md_job(&mut job, &shown, ctx.hl);
            ui.scope(|ui| {
                ui.set_max_width((width - reserved).max(80.0));
                ui.add(egui::Label::new(job).selectable(true).wrap());
            });
        });

    let corner = block.response.rect.right_top() + egui::vec2(-4.0, 4.0);
    let rect = egui::Rect::from_min_size(corner - egui::vec2(button.x, 0.0), button);
    if !lang.is_empty() {
        ui.painter().text(
            rect.left_center() - egui::vec2(6.0, 0.0),
            egui::Align2::RIGHT_CENTER,
            lang,
            font.clone(),
            ui.visuals().weak_text_color(),
        );
    }
    // By its place and its code: two blocks may hold the same code, and every
    // message of a conversation is drawn into one `Ui`.
    let key = ui
        .next_auto_id()
        .with(("octa_code_copied", content_hash(code)));
    let now = ui.input(|i| i.time);
    let since = ui.data(|d| d.get_temp::<f64>(key)).map(|at| now - at);
    let just_copied = since.is_some_and(|s| (0.0..COPIED_SECONDS).contains(&s));
    let label = if just_copied { &copied } else { &copy };
    // A child of its own: `Ui::put` would move the cursor up to the button's
    // lower edge and draw what follows over a tall block.
    let clicked = ui
        .new_child(
            egui::UiBuilder::new()
                .id_salt(("octa_code_copy", key))
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Max)),
        )
        .add(egui::Button::new(RichText::new(label).font(font)).min_size(button))
        .on_hover_text(octa::i18n::t("view.copy_code_hint"))
        .clicked();
    if clicked {
        ui.ctx().copy_text(code.to_string());
        ui.data_mut(|d| d.insert_temp(key, now));
    }
    if clicked || just_copied {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// How many drawn diagrams are kept. Each edit of a diagram's text is a new
/// picture, so without a limit typing in the editor would keep them all.
const MERMAID_KEPT: usize = 32;

/// The diagrams drawn so far, newest last: the hash of text and theme, and
/// the picture, or `None` for text that is no diagram.
type MermaidPictures = Vec<(u64, Option<egui::TextureHandle>)>;

/// A ```` ```mermaid ```` block as its diagram. Text the renderer cannot draw
/// is shown as the code block it is, with a line saying why.
fn render_mermaid_block(ui: &mut egui::Ui, content: &str, lang: &str, ctx: &BlockCtx<'_>) {
    let dark = ui.visuals().dark_mode;
    let key = content_hash(content) ^ u64::from(dark);
    let cache_id = egui::Id::new("octa_mermaid_pictures");
    let kept = ui.data(|d| d.get_temp::<MermaidPictures>(cache_id));
    let found = kept
        .as_ref()
        .and_then(|k| k.iter().find(|(h, _)| *h == key))
        .map(|(_, picture)| picture.clone());
    // Drawn outside the data lock: making a texture asks the context too.
    let picture = found.unwrap_or_else(|| {
        let picture = octa::data::mermaid::render(content, dark).ok().map(|rgba| {
            crate::app::dialogs::binary_viewer::picture_texture(ui.ctx(), "mermaid", rgba)
        });
        let mut kept = kept.unwrap_or_default();
        if kept.len() >= MERMAID_KEPT {
            kept.remove(0);
        }
        kept.push((key, picture.clone()));
        ui.data_mut(|d| d.insert_temp(cache_id, kept));
        picture
    });
    match picture {
        Some(texture) => {
            let full = texture.size_vec2();
            let scale = (ui.available_width() / full.x).min(1.0);
            ui.add(egui::Image::new((texture.id(), full * scale)));
        }
        None => {
            render_code_block(ui, content, lang, ctx);
            ui.weak(octa::i18n::t("view.mermaid_failed"));
        }
    }
}

#[cfg(test)]
#[path = "markdown_tests.rs"]
mod tests;
