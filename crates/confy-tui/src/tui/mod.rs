pub mod app;
pub mod editor;
mod input;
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
use input::KeyOutcome;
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
    let mut schema_loader = schema_io::SchemaLoader::default();
    let mut reported = None;
    loop {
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
            let size = terminal.size()?;
            match input::handle_key(app, key, size) {
                KeyOutcome::Continue => {}
                KeyOutcome::Quit => return Ok(()),
                KeyOutcome::EditNode => with_editor_screen(terminal, || app.edit_node())?,
                KeyOutcome::EditPending => {
                    with_editor_screen(terminal, || app.spawn_pending_external_edit())?;
                }
            }
        }
    }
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
