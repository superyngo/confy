//! What a key press does in each mode. Nothing here needs a terminal: the event loop
//! passes the screen size in and carries out the [`KeyOutcome`].

use super::app::{self, App};
use super::{keys, state, ui};
use confy_core::session;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Size;
use state::ConvertStep;

/// What the event loop has to do after a key.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum KeyOutcome {
    Continue,
    Quit,
    /// Hand the terminal to `$EDITOR` for the node under the cursor.
    EditNode,
    /// The same for the edit the action menu staged.
    EditPending,
}

/// One key press. An open popup or text field takes every key.
pub(super) fn handle_key(app: &mut App, key: KeyEvent, size: Size) -> KeyOutcome {
    if matches!(app.session.mode, state::Mode::Prompt(_)) {
        return prompt_key(app, key);
    } else if matches!(app.session.mode, state::Mode::Filter) {
        filter_key(app, key);
    } else if matches!(app.session.mode, state::Mode::Detail) {
        detail_key(app, key, size);
    } else if matches!(app.session.mode, state::Mode::Edit(_)) {
        edit_key(app, key);
    } else if matches!(app.session.mode, state::Mode::Help(_)) {
        help_key(app, key, size);
    } else if matches!(app.session.mode, state::Mode::TypeFilter) {
        type_filter_key(app, key, size);
    } else if app.lang_picker.is_some() {
        lang_picker_key(app, key);
    } else if app.diag_overlay_open {
        diag_key(app, key);
    } else if matches!(app.session.mode, state::Mode::KindSwitch(_)) {
        kind_switch_key(app, key);
    } else if matches!(app.session.mode, state::Mode::AddPicker(_)) {
        add_picker_key(app, key, size);
    } else if matches!(app.session.mode, state::Mode::ActionMenu { .. }) {
        return action_menu_key(app, key);
    } else if matches!(app.session.mode, state::Mode::SchemaEnum(_)) {
        schema_enum_key(app, key, size);
    } else if matches!(app.session.mode, state::Mode::Convert(_)) {
        convert_key(app, key);
    } else {
        return normal_key(app, key, size);
    }
    KeyOutcome::Continue
}

/// While a prompt is open, it captures ALL input: char keys go to the
/// prompt handler, Esc dismisses, and every other key is swallowed so
/// navigation can't move the cursor mid-prompt (which would split a
/// multi-fragment paste across two targets). MovePending is deliberately
/// NOT locked — the user navigates to choose the move target there.
fn prompt_key(app: &mut App, key: KeyEvent) -> KeyOutcome {
    match key.code {
        KeyCode::Char(c) => match app.handle_prompt_key(c) {
            app::PromptOutcome::Quit => return KeyOutcome::Quit,
            app::PromptOutcome::Consumed => {}
        },
        KeyCode::Esc => app.escape(),
        _ => {}
    }
    KeyOutcome::Continue
}

/// Filter input: an inline text field — type to filter, edit at the
/// caret (Backspace/Del), move it (Left/Right/Home/End). Enter locks in
/// the filtered set (filtered-result selection); Esc clears the filter.
fn filter_key(app: &mut App, key: KeyEvent) {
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
}

/// Detail view: scroll with ↑/↓/j/k, PgUp/PgDn, Home/End; Esc/Enter/
/// Space/i dismiss. Height adapts to content; long values scroll within.
fn detail_key(app: &mut App, key: KeyEvent, size: Size) {
    // Compute the popup's inner viewport + content height to clamp scrolling.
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
        KeyCode::Esc | KeyCode::Enter | KeyCode::Char('i') | KeyCode::Char(' ') => app.escape(),
        _ => {}
    }
}

/// Inline editor: type into the buffer; Enter commits, Esc cancels.
/// Left/Right move the in-buffer cursor (not the value-nudge bindings).
fn edit_key(app: &mut App, key: KeyEvent) {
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
}

/// Help overlay: ↑/↓/PgUp/PgDn/Home/End scroll; Esc or ? dismisses.
fn help_key(app: &mut App, key: KeyEvent, size: Size) {
    let active_tab = match app.session.mode {
        state::Mode::Help(t) => t,
        _ => unreachable!(),
    };
    let text = match active_tab {
        state::HelpTab::Help => keys::help_text(app.doc_format(), app.session.lang),
        state::HelpTab::About => app.about_text(),
    };
    // Mirror draw_help_overlay's geometry: popup is 65% of terminal
    // width, content wraps within it (minus 2 borders + 4 padding each side/top-bottom).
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
            app.session.apply(session::Intent::ToggleHelpTab);
            app.help_set_scroll(0);
        }
        KeyCode::Esc | KeyCode::Char('?') => app.escape(),
        _ => {}
    }
}

/// Type-filter popup: arrows move the cursor, Space toggles the focused
/// cell, Enter applies (→ FilterResults/Normal), Esc peels the type
/// filter. Home/End jump to the first/last row; PageUp/PageDown jump by
/// one popup-height's worth of nav rows (`ui::type_filter_page_step`,
/// sized off the same layout the popup renders, so a page always
/// matches what's actually on screen). Every toggle live-updates the
/// filtered background. All other keys are swallowed so the popup is
/// modal.
fn type_filter_key(app: &mut App, key: KeyEvent, size: Size) {
    let fmt = app.doc_format();
    match key.code {
        KeyCode::Up => app.type_filter_move(-1, 0),
        KeyCode::Down => app.type_filter_move(1, 0),
        KeyCode::Left => app.type_filter_move(0, -1),
        KeyCode::Right => app.type_filter_move(0, 1),
        KeyCode::Home => {
            let n = session::type_filter::nav_rows(fmt).len() as i32;
            app.type_filter_move(-n, 0);
        }
        KeyCode::End => {
            let n = session::type_filter::nav_rows(fmt).len() as i32;
            app.type_filter_move(n, 0);
        }
        KeyCode::PageUp => {
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            let step = ui::type_filter_page_step(fmt, area);
            app.type_filter_move(-step, 0);
        }
        KeyCode::PageDown => {
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            let step = ui::type_filter_page_step(fmt, area);
            app.type_filter_move(step, 0);
        }
        KeyCode::Char(' ') => app.type_filter_toggle(),
        KeyCode::Enter => app.commit_type_filter(),
        KeyCode::Esc => app.escape(),
        _ => {}
    }
}

/// Language picker (host-side mini-mode, not a core `Mode`): Up/Down
/// (or j/k) move the selection, Enter applies + persists, Esc cancels.
/// Modal — other keys swallowed.
fn lang_picker_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => app.lang_picker_move(-1),
        KeyCode::Down | KeyCode::Char('j') => app.lang_picker_move(1),
        KeyCode::Enter => app.lang_picker_commit(),
        KeyCode::Esc => app.exit_lang_picker(),
        _ => {}
    }
}

/// Diag ring overlay (host-side mini-mode, not a core `Mode`):
/// read-only, Esc or ~ closes. Modal — other keys swallowed.
fn diag_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Esc | KeyCode::Char('~') => app.diag_overlay_open = false,
        _ => {}
    }
}

/// Kind-switch popup: Up/Down (or j/k) move the selection, Enter
/// applies the conversion, Esc cancels. Modal — other keys swallowed.
fn kind_switch_key(app: &mut App, key: KeyEvent) {
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => app.kind_switch_move(-1),
        KeyCode::Down | KeyCode::Char('j') => app.kind_switch_move(1),
        KeyCode::Enter => app.kind_switch_commit(),
        KeyCode::Esc => app.escape(),
        _ => {}
    }
}

/// Add-type picker (modal): mirrors the SchemaEnum block exactly
/// (Up/Down/jk move by one, wraps; Home/End/PageUp/PageDown jump,
/// clamped; Enter commits + rebuilds rows; Esc cancels via the
/// session's escape dispatch — nothing was inserted yet, so this
/// never touches History). Other keys swallowed.
fn add_picker_key(app: &mut App, key: KeyEvent, size: Size) {
    let option_count = match &app.session.mode {
        state::Mode::AddPicker(st) => st.options.len(),
        _ => 0,
    };
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.session.apply(session::Intent::AddPickerMove(-1));
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.session.apply(session::Intent::AddPickerMove(1));
        }
        KeyCode::Home => {
            app.session
                .apply(session::Intent::AddPickerJump(-(option_count as i32)));
        }
        KeyCode::End => {
            app.session
                .apply(session::Intent::AddPickerJump(option_count as i32));
        }
        KeyCode::PageUp => {
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            let step = ui::add_picker_page_step(option_count, area);
            app.session.apply(session::Intent::AddPickerJump(-step));
        }
        KeyCode::PageDown => {
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            let step = ui::add_picker_page_step(option_count, area);
            app.session.apply(session::Intent::AddPickerJump(step));
        }
        KeyCode::Enter => {
            app.session.apply(session::Intent::AddPickerCommit);
            app.rebuild_rows();
        }
        KeyCode::Esc => app.escape(),
        _ => {}
    }
}

/// Action menu popup: Up/Down (or j/k) move the cursor (skipping
/// disabled items), Home/End jump to the first/last enabled item,
/// PageUp/PageDown page by `ACTION_MENU_PAGE_STEP` — all wrap,
/// same stride-skip semantics as the arrows. Enter commits, Esc
/// cancels. Modal — other keys swallowed.
fn action_menu_key(app: &mut App, key: KeyEvent) -> KeyOutcome {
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
                return KeyOutcome::EditPending;
            }
        }
        KeyCode::Esc => app.escape(),
        _ => {}
    }
    KeyOutcome::Continue
}

/// Schema-constrained enum/const picker (modal): Up/Down (or j/k)
/// move the selection by one (wraps — `schema_enum_move`), Home/End
/// jump to the first/last option, PageUp/PageDown jump a screenful
/// (`ui::schema_enum_page_step`, sized off the same popup layout
/// the renderer draws, so a page always matches what's on screen —
/// same convention as the `f` type-filter popup's paging). Jump
/// moves clamp instead of wrapping (`schema_enum_jump`). Enter
/// applies + rebuilds the render rows, Esc cancels via the
/// session's escape dispatch (which removes a placeholder node
/// when the picker was opened via "add into an enum-constrained
/// field"). Other keys swallowed.
fn schema_enum_key(app: &mut App, key: KeyEvent, size: Size) {
    let option_count = match &app.session.mode {
        state::Mode::SchemaEnum(st) => st.options.len(),
        _ => 0,
    };
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            app.session.apply(session::Intent::SchemaEnumMove(-1));
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.session.apply(session::Intent::SchemaEnumMove(1));
        }
        KeyCode::Home => {
            app.session
                .apply(session::Intent::SchemaEnumJump(-(option_count as i32)));
        }
        KeyCode::End => {
            app.session
                .apply(session::Intent::SchemaEnumJump(option_count as i32));
        }
        KeyCode::PageUp => {
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            let step = ui::schema_enum_page_step(option_count, area);
            app.session.apply(session::Intent::SchemaEnumJump(-step));
        }
        KeyCode::PageDown => {
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            let step = ui::schema_enum_page_step(option_count, area);
            app.session.apply(session::Intent::SchemaEnumJump(step));
        }
        KeyCode::Enter => {
            app.session.apply(session::Intent::SchemaEnumCommit);
            app.rebuild_rows();
        }
        KeyCode::Esc => app.escape(),
        _ => {}
    }
}

/// Document-conversion flow (modal). The step decides the keys:
///   Format  — Up/Down (j/k) pick a target, Enter advances, Esc cancels.
///   Path    — caret text field for the output path, Enter renders.
///   Confirm — y/Enter writes (lossy), n/Esc cancels.
fn convert_key(app: &mut App, key: KeyEvent) {
    let state::Mode::Convert(ref st) = app.session.mode else {
        return;
    };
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
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => app.convert_confirm(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => app.escape(),
            _ => {}
        },
    }
}

fn normal_key(app: &mut App, key: KeyEvent, size: Size) -> KeyOutcome {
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
        keys::KeyAction::PageUp => app.page_up(size.height as usize / 2),
        keys::KeyAction::PageDown => app.page_down(size.height as usize / 2),
        keys::KeyAction::Home => app.cursor_home(),
        keys::KeyAction::End => app.cursor_end(),
        keys::KeyAction::ToggleExpand => {
            if app.session.clipboard.is_some() {
                // Paste mode: only the `Into` (on-branch) slot toggles the
                // branch; the green-line `After` slot is about the gap, not
                // the branch, so Space is a no-op there.
                if matches!(app.effective_paste_slot(), state::PasteSlot::Into(_)) {
                    app.toggle_expand();
                    app.rebuild_rows();
                    // rebuild reset the slot — keep the user on the branch.
                    app.session
                        .apply(session::Intent::SetPasteSlot(state::PasteSlot::Into(
                            app.session.cursor.clone(),
                        )));
                }
            } else if let Some(r) = app.cursor_row() {
                let is_branch = r.is_branch;
                // Space: branch toggles expand, leaf opens detail — the
                // actual decision lives once in `Session::apply`; only
                // rebuild when it does (opening detail changes no rows).
                app.session.apply(session::Intent::ToggleExpand);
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
            let outcome = app.session.apply(session::Intent::QuitRequested);
            if outcome.quit {
                return KeyOutcome::Quit;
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
                app.session.dispatch(session::Intent::SetHostNotice {
                    key: "core.clipboard.action-locked".to_string(),
                    args: vec![],
                    source: session::notice::NoticeSource::HostTui,
                });
                return KeyOutcome::Continue;
            }
            if app.edit_target_kind() == app::EditKind::Inline {
                app.begin_inline_edit();
            } else {
                return KeyOutcome::EditNode;
            }
        }
        keys::KeyAction::EditExternal => {
            if app.session.clipboard.is_some() {
                app.session.dispatch(session::Intent::SetHostNotice {
                    key: "core.clipboard.action-locked".to_string(),
                    args: vec![],
                    source: session::notice::NoticeSource::HostTui,
                });
                return KeyOutcome::Continue;
            }
            return KeyOutcome::EditNode;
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
                app.session.dispatch(session::Intent::SetHostNotice {
                    key: "core.clipboard.action-locked".to_string(),
                    args: vec![],
                    source: session::notice::NoticeSource::HostTui,
                });
                return KeyOutcome::Continue;
            }
            // Don't open lang picker while diag overlay is active.
            if app.diag_overlay_open {
                return KeyOutcome::Continue;
            }
            app.open_lang_picker();
        }
        keys::KeyAction::ToggleDiag => {
            // Don't open diag overlay while lang picker is active.
            if app.lang_picker.is_some() {
                return KeyOutcome::Continue;
            }
            app.diag_overlay_open = true;
        }
        keys::KeyAction::Noop => {}
    }
    KeyOutcome::Continue
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::document::ConfigDocument;
    use crossterm::event::KeyModifiers;
    use state::Mode;

    const DOC: &str = "a = 1\nlvl = \"low\"\n[t]\nx = [1, 2]\ny = 2\n";

    fn app(text: &str) -> App {
        let doc = crate::model::document::DocFormat::Toml;
        App::new(crate::model::any_doc::AnyDocument::from_str_as(text, doc).unwrap())
    }

    fn press(app: &mut App, code: KeyCode) -> KeyOutcome {
        let size = Size::new(80, 24);
        handle_key(app, KeyEvent::new(code, KeyModifiers::NONE), size)
    }

    /// Presses each character; none of them may end the loop or open the editor.
    fn type_in(app: &mut App, keys: &str) {
        for c in keys.chars() {
            assert_eq!(press(app, KeyCode::Char(c)), KeyOutcome::Continue, "{c}");
        }
    }

    fn text(app: &App) -> String {
        app.session.doc.as_ref().unwrap().serialize()
    }

    #[test]
    fn a_text_field_takes_the_keys_of_commands() {
        let mut app = app(DOC);
        type_in(&mut app, "/qd");
        assert!(matches!(app.session.mode, Mode::Filter));
        assert_eq!(app.session.filter, "qd");
        press(&mut app, KeyCode::Backspace);
        press(&mut app, KeyCode::Home);
        type_in(&mut app, "z");
        assert_eq!(app.session.filter, "zq");
        press(&mut app, KeyCode::Esc);

        type_in(&mut app, "e");
        assert!(matches!(app.session.mode, Mode::Edit(_)));
        press(&mut app, KeyCode::Backspace);
        type_in(&mut app, "42");
        press(&mut app, KeyCode::Enter);
        assert_eq!(text(&app), DOC.replace("a = 1", "a = 42"));
        type_in(&mut app, "e9");
        press(&mut app, KeyCode::Esc);
        assert_eq!(text(&app), DOC.replace("a = 1", "a = 42"));
    }

    #[test]
    fn a_popup_takes_every_key_until_it_closes() {
        // The key that opens it, and whether it is open.
        type Open = fn(&App) -> bool;
        let popups: [(char, Open); 8] = [
            ('i', |a| matches!(a.session.mode, Mode::Detail)),
            ('?', |a| matches!(a.session.mode, Mode::Help(_))),
            ('f', |a| matches!(a.session.mode, Mode::TypeFilter)),
            ('K', |a| matches!(a.session.mode, Mode::KindSwitch(_))),
            ('a', |a| matches!(a.session.mode, Mode::AddPicker(_))),
            ('m', |a| matches!(a.session.mode, Mode::ActionMenu { .. })),
            ('C', |a| matches!(a.session.mode, Mode::Convert(_))),
            ('l', |a| a.lang_picker.is_some()),
        ];
        for (key, is_open) in popups {
            let mut app = app(DOC);
            assert!(!is_open(&app));
            type_in(&mut app, &key.to_string());
            assert!(is_open(&app), "{key}");
            for code in [
                KeyCode::Char('d'),
                KeyCode::Char('q'),
                KeyCode::Down,
                KeyCode::PageDown,
                KeyCode::PageUp,
                KeyCode::End,
                KeyCode::Home,
                KeyCode::Up,
            ] {
                assert_eq!(press(&mut app, code), KeyOutcome::Continue, "{key} {code}");
                assert!(is_open(&app), "{key} {code}");
            }
            press(&mut app, KeyCode::Esc);
            assert!(!is_open(&app), "{key}");
            assert_eq!(text(&app), DOC, "{key}");
        }
        let mut app = app(DOC);
        type_in(&mut app, "~d");
        assert!(app.diag_overlay_open);
        type_in(&mut app, "~");
        assert!(!app.diag_overlay_open);
        assert_eq!(text(&app), DOC);
    }

    #[test]
    fn a_popup_applies_its_choice() {
        let mut app = app(DOC);
        type_in(&mut app, "K");
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(text(&app), DOC.replace("a = 1", "a = 0o1"));

        app.session.apply_schema_text(
            confy_core::schema::SchemaSource::Local("s".into()),
            Ok(r#"{"properties": {"lvl": {"enum": ["low", "mid", "high"]}}}"#.into()),
        );
        press(&mut app, KeyCode::Down);
        type_in(&mut app, "e");
        assert!(matches!(app.session.mode, Mode::SchemaEnum(_)));
        press(&mut app, KeyCode::End);
        press(&mut app, KeyCode::Enter);
        assert!(text(&app).contains("lvl = \"high\""), "{}", text(&app));
    }

    #[test]
    fn quitting_asks_only_about_unsaved_changes() {
        let q = KeyCode::Char('q');
        assert_eq!(press(&mut app(DOC), q), KeyOutcome::Quit);
        let mut app = app(DOC);
        press(&mut app, KeyCode::Right);
        assert_eq!(press(&mut app, q), KeyOutcome::Continue);
        assert!(matches!(app.session.mode, Mode::Prompt(_)));
        assert_eq!(press(&mut app, KeyCode::Down), KeyOutcome::Continue);
        assert_eq!(press(&mut app, KeyCode::Char('y')), KeyOutcome::Quit);
    }

    #[test]
    fn the_editor_is_left_to_the_event_loop() {
        let mut app = app(DOC);
        assert_eq!(press(&mut app, KeyCode::Char('E')), KeyOutcome::EditNode);
        // A table has no inline editor.
        press(&mut app, KeyCode::End);
        assert_eq!(press(&mut app, KeyCode::Char('e')), KeyOutcome::EditNode);
        // Not while rows wait to be pasted.
        type_in(&mut app, "ceE");
        assert!(app.session.notice.is_some());
        press(&mut app, KeyCode::Esc);
        // The menu's Edit item, on the same row.
        type_in(&mut app, "m");
        // Its first item.
        assert_eq!(press(&mut app, KeyCode::Enter), KeyOutcome::EditPending);
        assert_eq!(text(&app), DOC);
    }
}
