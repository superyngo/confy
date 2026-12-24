pub mod app;
pub mod editor;
pub mod insertion;
pub mod keys;
pub mod overlay_action_menu;
pub mod overlay_add_picker;
pub mod overlay_convert;
pub mod overlay_detail;
pub mod overlay_diag;
pub mod overlay_help;
pub mod overlay_kind_switch;
pub mod overlay_lang_picker;
pub mod overlay_schema_enum;
pub mod overlay_type_filter;
pub mod schema_io;
pub mod search;
pub mod selection;
pub mod state;
pub mod type_filter;
pub mod ui;

use anyhow::Result;
use confy_core::model::document::ConfigDocument;
use crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::path::Path;

pub fn run(
    path: &Path,
    format: crate::model::document::DocFormat,
    lang: confy_core::session::Lang,
) -> Result<()> {
    let crate::LoadedDocument { doc, bom, text } = crate::load_document(path, format)?;
    let mut app = app::App::new(doc);
    app.session.set_lang(lang);
    app.source_path = Some(path.to_path_buf());
    app.bom = bom;
    app.disk_text = Some(text);

    // `strict_json` drives the per-row comment-advisory decoration
    // (`ViewRow.comment_advisory`) — only the host knows whether the real
    // extension is plain `.json` (not `.jsonc`); confy-core treats both
    // identically as `DocFormat::Json`. A one-shot toast additionally fires
    // when the file already had comments at open (the "surprise" case) —
    // comments added later in-session are covered by the persistent
    // `comment_advisory` row projection instead and don't need a second notice.
    let is_plain_json = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_plain_json {
        app.session
            .apply(confy_core::session::Intent::SetStrictJson(true));
        if app
            .session
            .doc
            .as_ref()
            .is_some_and(|d| d.had_comments_at_open())
        {
            app.session
                .dispatch(confy_core::session::Intent::SetHostNotice {
                    key: "tui.host.json-comments-detected".to_string(),
                    args: vec![],
                    source: confy_core::session::notice::NoticeSource::HostTui,
                });
        }
    }
    // Loaded by the event loop, in the background.
    app.session.pending_schema_fetch = app.session.detect_and_request_schema();

    // Restore the terminal even if the event loop panics, so a crash never
    // leaves the user's shell stuck in raw mode / the alternate screen.
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
        prev_hook(info);
    }));

    enable_raw_mode()?;
    // If entering the alternate screen or building the terminal fails AFTER raw
    // mode is on, disable raw mode before returning so the shell isn't left stuck
    // (the panic hook only covers panics, not `?`-propagated errors).
    let mut terminal = {
        let setup = (|| -> Result<_> {
            let mut stdout = std::io::stdout();
            execute!(stdout, EnterAlternateScreen)?;
            let backend = ratatui::backend::CrosstermBackend::new(stdout);
            Ok(ratatui::Terminal::new(backend)?)
        })();
        match setup {
            Ok(t) => t,
            Err(e) => {
                let _ = disable_raw_mode();
                return Err(e);
            }
        }
    };

    let result = run_event_loop(&mut terminal, &mut app);

    // Best-effort teardown: never let a cleanup error mask the event-loop result.
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();

    result
}

/// Wipe the screen and force the next `draw` to repaint every cell — used after
/// an `$EDITOR` round trip, when the alternate screen has been torn down and
/// re-entered. Deliberately `resize` rather than `Terminal::clear`: since
/// ratatui 0.30 `clear` first queries the cursor position (a DSR round trip),
/// which errors out after a 2 s wait on terminals/PTYs that don't answer it —
/// a cosmetic clear must never abort the session.
fn full_redraw(
    terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
) -> Result<()> {
    let size = terminal.size()?;
    terminal.resize(ratatui::layout::Rect::new(0, 0, size.width, size.height))?;
    Ok(())
}

/// Hand the terminal to `$EDITOR` for the duration of `edit`: cooked mode on the
/// main screen, then back to the TUI. Every editor spawn goes through here.
fn with_editor_screen(
    terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
    edit: impl FnOnce(),
) -> Result<()> {
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    edit();
    let _ = execute!(terminal.backend_mut(), EnterAlternateScreen);
    let _ = enable_raw_mode();
    full_redraw(terminal)
}

/// Load the schema the document asks for, and apply one that has arrived. A
/// mutation may have changed the in-document hint (edited `$schema` / modeline /
/// `#:schema` comment): `Session` recomputes it after every mutation and stages
/// it in `pending_schema_fetch`, also to retry one that failed. `reported` is
/// the source whose failure the user has been told about.
fn update_schema(
    app: &mut app::App,
    loader: &mut schema_io::SchemaLoader,
    reported: &mut Option<confy_core::schema::SchemaSource>,
) {
    if let Some(source) = app.session.pending_schema_fetch.take() {
        let open_file_dir = app
            .source_path
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or_else(|| Path::new("."));
        loader.start(source, open_file_dir);
    }
    let Some((source, text)) = loader.finished() else {
        return;
    };
    // The hint may be gone by now.
    if app.session.detect_and_request_schema().as_ref() != Some(&source) {
        return;
    }
    let load_error = text.as_ref().err().cloned();
    app.session.apply_schema_text(source.clone(), text);
    match load_error {
        None => *reported = None,
        Some(err) if reported.as_ref() != Some(&source) => {
            app.session
                .dispatch(confy_core::session::Intent::SetHostNotice {
                    key: "tui.host.schema-load-error".to_string(),
                    args: vec![err],
                    source: confy_core::session::notice::NoticeSource::HostTui,
                });
            *reported = Some(source);
        }
        Some(_) => {}
    }
    app.rebuild_rows();
}

fn run_event_loop(
    terminal: &mut ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
    app: &mut app::App,
) -> Result<()> {
    use crossterm::event::{self, Event, KeyEventKind};
    let mut should_quit = false;
    let mut schema_loader = schema_io::SchemaLoader::default();
    let mut reported = None;
    while !should_quit {
        update_schema(app, &mut schema_loader, &mut reported);
        // Keep the inline editor's horizontal viewport in sync with the cursor at
        // the current terminal width before drawing.
        if let crate::tui::state::Mode::Edit(ref e) = app.session.mode {
            let total = terminal.size()?.width;
            let w = if e.field == crate::tui::state::EditField::Name {
                ui::name_col_width(total) as usize
            } else {
                ui::value_col_width(total)
            };
            app.edit_clamp_scroll(w);
        }
        terminal.draw(|f| ui::draw(f, app))?;
        // Only while a schema loads does the loop wake up without a key.
        if schema_loader.is_loading() && !event::poll(std::time::Duration::from_millis(100))? {
            continue;
        }
        if let Event::Key(key) = event::read()? {
            if key.kind != KeyEventKind::Press {
                continue;
            }
            // While a prompt is open, it captures ALL input: char keys go to the
            // prompt handler, Esc dismisses, and every other key is swallowed so
            // navigation can't move the cursor mid-prompt (which would split a
            // multi-fragment paste across two targets). MovePending is deliberately
            // NOT locked — the user navigates to choose the move target there.
            if matches!(app.session.mode, crate::tui::state::Mode::Prompt(_)) {
                match key.code {
                    crossterm::event::KeyCode::Char(c) => match app.handle_prompt_key(c) {
                        crate::tui::app::PromptOutcome::Quit => should_quit = true,
                        crate::tui::app::PromptOutcome::Consumed => {}
                    },
                    crossterm::event::KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Filter input: an inline text field — type to filter, edit at the
            // caret (Backspace/Del), move it (Left/Right/Home/End). Enter locks in
            // the filtered set (filtered-result selection); Esc clears the filter.
            if matches!(app.session.mode, crate::tui::state::Mode::Filter) {
                use crossterm::event::KeyCode;
                match key.code {
                    KeyCode::Char(c) => app.filter_char(c),
                    KeyCode::Backspace => app.filter_backspace(),
                    KeyCode::Delete => app.filter_delete(),
                    KeyCode::Left => app.filter_cursor_left(),
                    KeyCode::Right => app.filter_cursor_right(),
                    KeyCode::Home => app.filter_cursor_home(),
                    KeyCode::End => app.filter_cursor_end(),
                    KeyCode::Tab => app.toggle_filter_match(),
                    KeyCode::Enter => app.commit_filter(),
                    KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Detail view: scroll with ↑/↓/j/k, PgUp/PgDn, Home/End; Esc/Enter/
            // Space/i dismiss. Height adapts to content; long values scroll within.
            if matches!(app.session.mode, crate::tui::state::Mode::Detail) {
                use crossterm::event::KeyCode;
                // Compute the popup's inner viewport + content height to clamp scrolling.
                let size = terminal.size()?;
                let text = ui::detail_full_text(app);
                let rect = ui::detail_popup_rect(
                    ratatui::layout::Rect::new(0, 0, size.width, size.height),
                    &text,
                );
                let inner_h = rect.height.saturating_sub(2);
                let inner_w = rect.width.saturating_sub(2);
                let content_lines = ui::wrapped_line_count(&text, inner_w);
                let max_scroll = (content_lines as u16).saturating_sub(inner_h);
                let page = inner_h.max(1) as i32;
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => app.detail_scroll_by(1, max_scroll),
                    KeyCode::Up | KeyCode::Char('k') => app.detail_scroll_by(-1, max_scroll),
                    KeyCode::PageDown => app.detail_scroll_by(page, max_scroll),
                    KeyCode::PageUp => app.detail_scroll_by(-page, max_scroll),
                    KeyCode::Home => app.detail_set_scroll(0),
                    KeyCode::End => app.detail_set_scroll(max_scroll),
                    KeyCode::Esc | KeyCode::Enter | KeyCode::Char('i') | KeyCode::Char(' ') => {
                        app.escape()
                    }
                    _ => {}
                }
                continue;
            }
            // Inline editor: type into the buffer; Enter commits, Esc cancels.
            // Left/Right move the in-buffer cursor (not the value-nudge bindings).
            if matches!(app.session.mode, crate::tui::state::Mode::Edit(_)) {
                use crossterm::event::KeyCode;
                match key.code {
                    KeyCode::Char(c) => app.edit_input_char(c),
                    KeyCode::Backspace => app.edit_backspace(),
                    KeyCode::Delete => app.edit_delete(),
                    KeyCode::Left => app.edit_cursor_left(),
                    KeyCode::Right => app.edit_cursor_right(),
                    KeyCode::Home => app.edit_cursor_home(),
                    KeyCode::End => app.edit_cursor_end(),
                    KeyCode::Tab | KeyCode::BackTab => app.edit_toggle_field(),
                    KeyCode::Enter => app.edit_commit(),
                    KeyCode::Esc => app.edit_cancel(),
                    _ => {}
                }
                continue;
            }
            // Help overlay: ↑/↓/PgUp/PgDn/Home/End scroll; Esc or ? dismisses.
            if matches!(app.session.mode, crate::tui::state::Mode::Help(_)) {
                use crossterm::event::KeyCode;
                let active_tab = match app.session.mode {
                    crate::tui::state::Mode::Help(t) => t,
                    _ => unreachable!(),
                };
                let text = match active_tab {
                    crate::tui::state::HelpTab::Help => {
                        keys::help_text(app.doc_format(), app.session.lang)
                    }
                    crate::tui::state::HelpTab::About => app.about_text(),
                };
                // Mirror draw_help_overlay's geometry: popup is 65% of terminal
                // width, content wraps within it (minus 2 borders + 4 padding each side/top-bottom).
                let size = terminal.size()?;
                let popup_width = (size.width * 65 / 100).min(size.width);
                let inner_w = popup_width.saturating_sub(6);
                let help_lines = ui::wrapped_line_count(&text, inner_w) as u16;
                let inner_h = size.height.saturating_sub(4);
                let max_scroll = help_lines.saturating_sub(inner_h);
                let page = inner_h.max(1) as i32;
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => app.help_scroll_by(1, max_scroll),
                    KeyCode::Up | KeyCode::Char('k') => app.help_scroll_by(-1, max_scroll),
                    KeyCode::PageDown => app.help_scroll_by(page, max_scroll),
                    KeyCode::PageUp => app.help_scroll_by(-page, max_scroll),
                    KeyCode::Home => app.help_set_scroll(0),
                    KeyCode::End => app.help_set_scroll(max_scroll),
                    KeyCode::Tab | KeyCode::BackTab => {
                        app.session
                            .apply(confy_core::session::Intent::ToggleHelpTab);
                        app.help_set_scroll(0);
                    }
                    KeyCode::Esc | KeyCode::Char('?') => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Type-filter popup: arrows move the cursor, Space toggles the focused
            // cell, Enter applies (→ FilterResults/Normal), Esc peels the type
            // filter. Home/End jump to the first/last row; PageUp/PageDown jump by
            // one popup-height's worth of nav rows (`ui::type_filter_page_step`,
            // sized off the same layout the popup renders, so a page always
            // matches what's actually on screen). Every toggle live-updates the
            // filtered background. All other keys are swallowed so the popup is
            // modal.
            if matches!(app.session.mode, crate::tui::state::Mode::TypeFilter) {
                use crossterm::event::KeyCode;
                let fmt = app.doc_format();
                match key.code {
                    KeyCode::Up => app.type_filter_move(-1, 0),
                    KeyCode::Down => app.type_filter_move(1, 0),
                    KeyCode::Left => app.type_filter_move(0, -1),
                    KeyCode::Right => app.type_filter_move(0, 1),
                    KeyCode::Home => {
                        let n = confy_core::session::type_filter::nav_rows(fmt).len() as i32;
                        app.type_filter_move(-n, 0);
                    }
                    KeyCode::End => {
                        let n = confy_core::session::type_filter::nav_rows(fmt).len() as i32;
                        app.type_filter_move(n, 0);
                    }
                    KeyCode::PageUp => {
                        let size = terminal.size()?;
                        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                        let step = ui::type_filter_page_step(fmt, area);
                        app.type_filter_move(-step, 0);
                    }
                    KeyCode::PageDown => {
                        let size = terminal.size()?;
                        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                        let step = ui::type_filter_page_step(fmt, area);
                        app.type_filter_move(step, 0);
                    }
                    KeyCode::Char(' ') => app.type_filter_toggle(),
                    KeyCode::Enter => app.commit_type_filter(),
                    KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Language picker (host-side mini-mode, not a core `Mode`): Up/Down
            // (or j/k) move the selection, Enter applies + persists, Esc cancels.
            // Modal — other keys swallowed.
            if app.lang_picker.is_some() {
                use crossterm::event::KeyCode;
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => app.lang_picker_move(-1),
                    KeyCode::Down | KeyCode::Char('j') => app.lang_picker_move(1),
                    KeyCode::Enter => app.lang_picker_commit(),
                    KeyCode::Esc => app.exit_lang_picker(),
                    _ => {}
                }
                continue;
            }
            // Diag ring overlay (host-side mini-mode, not a core `Mode`):
            // read-only, Esc or ~ closes. Modal — other keys swallowed.
            if app.diag_overlay_open {
                use crossterm::event::KeyCode;
                match key.code {
                    KeyCode::Esc | KeyCode::Char('~') => app.diag_overlay_open = false,
                    _ => {}
                }
                continue;
            }
            // Kind-switch popup: Up/Down (or j/k) move the selection, Enter
            // applies the conversion, Esc cancels. Modal — other keys swallowed.
            if matches!(app.session.mode, crate::tui::state::Mode::KindSwitch(_)) {
                use crossterm::event::KeyCode;
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => app.kind_switch_move(-1),
                    KeyCode::Down | KeyCode::Char('j') => app.kind_switch_move(1),
                    KeyCode::Enter => app.kind_switch_commit(),
                    KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Add-type picker (modal): mirrors the SchemaEnum block exactly
            // (Up/Down/jk move by one, wraps; Home/End/PageUp/PageDown jump,
            // clamped; Enter commits + rebuilds rows; Esc cancels via the
            // session's escape dispatch — nothing was inserted yet, so this
            // never touches History). Other keys swallowed.
            if matches!(app.session.mode, crate::tui::state::Mode::AddPicker(_)) {
                use crossterm::event::KeyCode;
                let option_count = match &app.session.mode {
                    crate::tui::state::Mode::AddPicker(st) => st.options.len(),
                    _ => 0,
                };
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        app.session
                            .apply(confy_core::session::Intent::AddPickerMove(-1));
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        app.session
                            .apply(confy_core::session::Intent::AddPickerMove(1));
                    }
                    KeyCode::Home => {
                        app.session
                            .apply(confy_core::session::Intent::AddPickerJump(
                                -(option_count as i32),
                            ));
                    }
                    KeyCode::End => {
                        app.session
                            .apply(confy_core::session::Intent::AddPickerJump(
                                option_count as i32,
                            ));
                    }
                    KeyCode::PageUp => {
                        let size = terminal.size()?;
                        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                        let step = ui::add_picker_page_step(option_count, area);
                        app.session
                            .apply(confy_core::session::Intent::AddPickerJump(-step));
                    }
                    KeyCode::PageDown => {
                        let size = terminal.size()?;
                        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                        let step = ui::add_picker_page_step(option_count, area);
                        app.session
                            .apply(confy_core::session::Intent::AddPickerJump(step));
                    }
                    KeyCode::Enter => {
                        app.session
                            .apply(confy_core::session::Intent::AddPickerCommit);
                        app.rebuild_rows();
                    }
                    KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Action menu popup: Up/Down (or j/k) move the cursor (skipping
            // disabled items), Home/End jump to the first/last enabled item,
            // PageUp/PageDown page by `ACTION_MENU_PAGE_STEP` — all wrap,
            // same stride-skip semantics as the arrows. Enter commits, Esc
            // cancels. Modal — other keys swallowed.
            if matches!(app.session.mode, crate::tui::state::Mode::ActionMenu { .. }) {
                use crossterm::event::KeyCode;
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => app.action_menu_move(-1),
                    KeyCode::Down | KeyCode::Char('j') => app.action_menu_move(1),
                    KeyCode::Home => app.action_menu_jump_edge(false),
                    KeyCode::End => app.action_menu_jump_edge(true),
                    KeyCode::PageUp => app.action_menu_move(-app::ACTION_MENU_PAGE_STEP),
                    KeyCode::PageDown => app.action_menu_move(app::ACTION_MENU_PAGE_STEP),
                    KeyCode::Enter => {
                        app.action_menu_commit();
                        // The menu's Edit item only stages the edit.
                        if app.session.pending_external_edit.is_some() {
                            with_editor_screen(terminal, || app.spawn_pending_external_edit())?;
                        }
                    }
                    KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Schema-constrained enum/const picker (modal): Up/Down (or j/k)
            // move the selection by one (wraps — `schema_enum_move`), Home/End
            // jump to the first/last option, PageUp/PageDown jump a screenful
            // (`ui::schema_enum_page_step`, sized off the same popup layout
            // the renderer draws, so a page always matches what's on screen —
            // same convention as the `f` type-filter popup's paging). Jump
            // moves clamp instead of wrapping (`schema_enum_jump`). Enter
            // applies + rebuilds the render rows, Esc cancels via the
            // session's escape dispatch (which removes a placeholder node
            // when the picker was opened via "add into an enum-constrained
            // field"). Other keys swallowed.
            if matches!(app.session.mode, crate::tui::state::Mode::SchemaEnum(_)) {
                use crossterm::event::KeyCode;
                let option_count = match &app.session.mode {
                    crate::tui::state::Mode::SchemaEnum(st) => st.options.len(),
                    _ => 0,
                };
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumMove(-1));
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumMove(1));
                    }
                    KeyCode::Home => {
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumJump(
                                -(option_count as i32),
                            ));
                    }
                    KeyCode::End => {
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumJump(
                                option_count as i32,
                            ));
                    }
                    KeyCode::PageUp => {
                        let size = terminal.size()?;
                        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                        let step = ui::schema_enum_page_step(option_count, area);
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumJump(-step));
                    }
                    KeyCode::PageDown => {
                        let size = terminal.size()?;
                        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
                        let step = ui::schema_enum_page_step(option_count, area);
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumJump(step));
                    }
                    KeyCode::Enter => {
                        app.session
                            .apply(confy_core::session::Intent::SchemaEnumCommit);
                        app.rebuild_rows();
                    }
                    KeyCode::Esc => app.escape(),
                    _ => {}
                }
                continue;
            }
            // Document-conversion flow (modal). The step decides the keys:
            //   Format  — Up/Down (j/k) pick a target, Enter advances, Esc cancels.
            //   Path    — caret text field for the output path, Enter renders.
            //   Confirm — y/Enter writes (lossy), n/Esc cancels.
            if let crate::tui::state::Mode::Convert(ref st) = app.session.mode {
                use crate::tui::state::ConvertStep;
                use crossterm::event::KeyCode;
                match st.step {
                    ConvertStep::Format => match key.code {
                        KeyCode::Up | KeyCode::Char('k') => app.convert_move(-1),
                        KeyCode::Down | KeyCode::Char('j') => app.convert_move(1),
                        KeyCode::Enter => app.convert_pick_format(),
                        KeyCode::Esc => app.escape(),
                        _ => {}
                    },
                    ConvertStep::Path => match key.code {
                        KeyCode::Char(c) => app.convert_path_char(c),
                        KeyCode::Backspace => app.convert_path_backspace(),
                        KeyCode::Delete => app.convert_path_delete(),
                        KeyCode::Left => app.convert_path_left(),
                        KeyCode::Right => app.convert_path_right(),
                        KeyCode::Home => app.convert_path_home(),
                        KeyCode::End => app.convert_path_end(),
                        // Toggle .json <-> .jsonc (item 1). Tab, not a printable
                        // char, so it never collides with typing the path.
                        KeyCode::Tab => app.convert_toggle_jsonc_ext(),
                        KeyCode::Enter => app.convert_run(),
                        KeyCode::Esc => app.escape(),
                        _ => {}
                    },
                    ConvertStep::Confirm => match key.code {
                        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                            app.convert_confirm()
                        }
                        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => app.escape(),
                        _ => {}
                    },
                }
                continue;
            }
            let action = keys::map_key(key);
            // Any non-shift-extend action ends the current shift multi-select
            // round, so the next Shift+Arrow begins a fresh one (unioned on top).
            if !matches!(
                action,
                keys::KeyAction::ExtendSelectUp | keys::KeyAction::ExtendSelectDown
            ) {
                app.session.last_action_was_shift_select = false;
            }
            // (This is the one direct `session.<field> =` left in the host, and
            // it is deliberate: `Session::apply` performs the same reset, but
            // several KeyActions — `~`, the language picker, `Noop` — are
            // handled entirely host-side and never reach `apply`, so dropping
            // this would leave a stale shift round open after them. F7.)
            match action {
                keys::KeyAction::CursorDown => app.cursor_down(),
                keys::KeyAction::CursorUp => app.cursor_up(),
                keys::KeyAction::PageUp => app.page_up(terminal.size()?.height as usize / 2),
                keys::KeyAction::PageDown => app.page_down(terminal.size()?.height as usize / 2),
                keys::KeyAction::Home => app.cursor_home(),
                keys::KeyAction::End => app.cursor_end(),
                keys::KeyAction::ToggleExpand => {
                    if app.session.clipboard.is_some() {
                        // Paste mode: only the `Into` (on-branch) slot toggles the
                        // branch; the green-line `After` slot is about the gap, not
                        // the branch, so Space is a no-op there.
                        if matches!(
                            app.effective_paste_slot(),
                            crate::tui::state::PasteSlot::Into(_)
                        ) {
                            app.toggle_expand();
                            app.rebuild_rows();
                            // rebuild reset the slot — keep the user on the branch.
                            app.session.apply(confy_core::session::Intent::SetPasteSlot(
                                crate::tui::state::PasteSlot::Into(app.session.cursor.clone()),
                            ));
                        }
                    } else if let Some(r) = app.cursor_row() {
                        let is_branch = r.is_branch;
                        // Space: branch toggles expand, leaf opens detail — the
                        // actual decision lives once in `Session::apply`; only
                        // rebuild when it does (opening detail changes no rows).
                        app.session.apply(confy_core::session::Intent::ToggleExpand);
                        if is_branch {
                            app.rebuild_rows();
                        }
                    }
                }
                keys::KeyAction::CollapseAll => app.collapse_all(),
                keys::KeyAction::ExpandAll => app.expand_all(),
                keys::KeyAction::ExpandLevel => app.expand_level(),
                keys::KeyAction::CollapseLevel => app.collapse_level(),
                keys::KeyAction::Quit => {
                    // Mirrors `Intent::QuitRequested`'s own confirm_quit gate:
                    // already in the ConfirmQuit prompt, y/n is handled via char.
                    let outcome = app
                        .session
                        .apply(confy_core::session::Intent::QuitRequested);
                    if outcome.quit {
                        should_quit = true;
                    }
                }
                keys::KeyAction::ToggleSelect => app.toggle_select(),
                keys::KeyAction::ExtendSelectUp => {
                    app.extend_select_up();
                }
                keys::KeyAction::ExtendSelectDown => {
                    app.extend_select_down();
                }
                keys::KeyAction::Info => app.toggle_detail(),
                keys::KeyAction::EditNode => {
                    if app.session.clipboard.is_some() {
                        app.session
                            .dispatch(confy_core::session::Intent::SetHostNotice {
                                key: "core.clipboard.action-locked".to_string(),
                                args: vec![],
                                source: confy_core::session::notice::NoticeSource::HostTui,
                            });
                        continue;
                    }
                    if app.edit_target_kind() == crate::tui::app::EditKind::Inline {
                        app.begin_inline_edit();
                    } else {
                        with_editor_screen(terminal, || app.edit_node())?;
                    }
                }
                keys::KeyAction::EditExternal => {
                    if app.session.clipboard.is_some() {
                        app.session
                            .dispatch(confy_core::session::Intent::SetHostNotice {
                                key: "core.clipboard.action-locked".to_string(),
                                args: vec![],
                                source: confy_core::session::notice::NoticeSource::HostTui,
                            });
                        continue;
                    }
                    with_editor_screen(terminal, || app.edit_node())?;
                }
                keys::KeyAction::AddNode => app.add_node(),
                keys::KeyAction::IncValue => app.nudge(1),
                keys::KeyAction::DecValue => app.nudge(-1),
                keys::KeyAction::Delete => app.delete_selected(),
                keys::KeyAction::Copy => app.copy_selected(),
                keys::KeyAction::Cut => app.cut_selected(),
                keys::KeyAction::Paste => app.paste(),
                keys::KeyAction::Remark => app.remark(),
                keys::KeyAction::Save => app.save(),
                keys::KeyAction::Undo => app.undo(),
                keys::KeyAction::Redo => app.redo(),
                keys::KeyAction::Escape => app.escape(),
                keys::KeyAction::Filter => app.enter_filter(),
                keys::KeyAction::TypeFilter => app.enter_type_filter(),
                keys::KeyAction::KindSwitch => app.open_kind_switch(),
                keys::KeyAction::ActionMenu => app.open_action_menu(),
                keys::KeyAction::Convert => app.open_convert(),
                keys::KeyAction::Help => app.enter_help(),
                keys::KeyAction::Rename => app.begin_inline_rename(),
                keys::KeyAction::LangPicker => {
                    if app.session.clipboard.is_some() {
                        app.session
                            .dispatch(confy_core::session::Intent::SetHostNotice {
                                key: "core.clipboard.action-locked".to_string(),
                                args: vec![],
                                source: confy_core::session::notice::NoticeSource::HostTui,
                            });
                        continue;
                    }
                    // Don't open lang picker while diag overlay is active.
                    if app.diag_overlay_open {
                        continue;
                    }
                    app.open_lang_picker();
                }
                keys::KeyAction::ToggleDiag => {
                    // Don't open diag overlay while lang picker is active.
                    if app.lang_picker.is_some() {
                        continue;
                    }
                    app.diag_overlay_open = true;
                }
                keys::KeyAction::Noop => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use confy_core::schema::SchemaSource;

    fn app(dir: &Path, text: &str) -> app::App {
        let doc = crate::model::document::DocFormat::Toml;
        let path = dir.join("f.toml");
        std::fs::write(&path, text).unwrap();
        let mut app = app::App::new(crate::load_document(&path, doc).unwrap().doc);
        app.source_path = Some(path);
        app.session.pending_schema_fetch = app.session.detect_and_request_schema();
        app
    }

    fn settle(
        app: &mut app::App,
        loader: &mut schema_io::SchemaLoader,
        reported: &mut Option<SchemaSource>,
    ) {
        update_schema(app, loader, reported);
        while loader.is_loading() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            update_schema(app, loader, reported);
        }
    }

    #[test]
    fn a_schema_loads_in_the_background_and_a_failure_is_told_once() {
        let dir = std::env::temp_dir().join(format!("confy_schema_bg_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = app(&dir, "#:schema ./s.json\na = 1\n");
        let (mut loader, mut reported) = (schema_io::SchemaLoader::default(), None);

        settle(&mut app, &mut loader, &mut reported);
        assert!(app.session.notice.take().is_some());
        // What an edit does after a failure.
        app.session.pending_schema_fetch = app.session.detect_and_request_schema();
        settle(&mut app, &mut loader, &mut reported);
        assert!(app.session.notice.is_none());

        std::fs::write(
            dir.join("s.json"),
            r#"{"properties":{"a":{"type":"string"}}}"#,
        )
        .unwrap();
        app.session.pending_schema_fetch = app.session.detect_and_request_schema();
        settle(&mut app, &mut loader, &mut reported);
        assert!(app.rows.iter().any(|r| r.violations.is_some()));

        // A hint that went away while its schema loaded.
        let mut app = self::app(&dir, "a = 1\n");
        loader.start(SchemaSource::Local("./s.json".into()), &dir);
        settle(&mut app, &mut loader, &mut reported);
        assert!(app.session.schema.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
