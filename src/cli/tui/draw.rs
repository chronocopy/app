//! Drawing the state. Every name that comes from a file system or a manifest goes through `safe`.

use chrono::DateTime;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};

use super::{
    app::{App, Cursor, Dialog, Focus, Job, Modal, Pane, Running, Step, Tab},
    tree::Row,
};
use crate::{
    cli::render::{files, number, safe},
    commands::{history::SnapshotInfo, local_time},
    domain::{history::Event, size},
};

const ACCENT: Color = Color::Green;

/// A bordered box, marked if the keys go to it.
fn boxed(frame: &mut Frame, area: Rect, title: String, focused: bool) -> Rect {
    let block = Block::bordered().title(title);
    let block = if focused { block.border_style(Style::new().fg(ACCENT)) } else { block };
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

/// At most `width` characters, losing the end.
fn cut(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.into();
    }
    match width.checked_sub(1) {
        Some(keep) => text.chars().take(keep).chain(['…']).collect(),
        None => String::new(),
    }
}

/// The lines of a list around the chosen one. Only those in view are built, however long the list is.
fn list(
    frame: &mut Frame,
    area: Rect,
    cursor: &mut Cursor,
    length: usize,
    focused: bool,
    line: impl Fn(usize, usize) -> Line<'static>,
) {
    let height = area.height as usize;
    cursor.page = height;
    // The view moves only when the chosen line would leave it.
    cursor.top = cursor.top.min(length.saturating_sub(height)).min(cursor.at);
    if height > 0 && cursor.at >= cursor.top + height {
        cursor.top = cursor.at + 1 - height;
    }
    let chosen = if focused { Modifier::REVERSED } else { Modifier::BOLD };
    let width = area.width as usize;
    let lines: Vec<_> = (cursor.top..length.min(cursor.top + height))
        .map(|i| {
            let line = line(i, width);
            if i == cursor.at { line.patch_style(Style::new().add_modifier(chosen)) } else { line }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

/// Text, wrapped by character so that no message is cut off.
fn pane(frame: &mut Frame, area: Rect, pane: &mut Pane) {
    let (width, height) = ((area.width as usize).max(1), area.height as usize);
    let rows = |line: &str| line.chars().count().div_ceil(width).max(1);
    pane.page = height;
    pane.total = pane.lines.iter().map(|line| rows(line)).sum();
    pane.scroll = pane.scroll.min(pane.total.saturating_sub(height));
    let mut skip = pane.scroll;
    let mut shown: Vec<Line> = Vec::with_capacity(height);
    for line in &pane.lines {
        let count = rows(line);
        if skip >= count {
            skip -= count;
            continue;
        }
        let mut characters = line.chars();
        for row in 0..count {
            let part: String = characters.by_ref().take(width).collect();
            if row >= skip && shown.len() < height {
                shown.push(part.into());
            }
        }
        skip = 0;
        if shown.len() == height {
            break;
        }
    }
    frame.render_widget(Paragraph::new(shown), area);
}

/// The newest progress lines, with the live one below them.
fn progress(frame: &mut Frame, area: Rect, running: &Running) {
    let height = (area.height as usize).saturating_sub(usize::from(running.status.is_some()));
    let start = running.lines.len().saturating_sub(height);
    let mut lines: Vec<Line> = running.lines[start..].iter().map(|line| line.as_str().into()).collect();
    lines.extend(running.status.as_deref().map(|status| Line::from(status).bold()));
    if lines.is_empty() {
        lines.push(format!("{}…", running.job.label()).into());
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn hint(frame: &mut Frame, area: Rect, text: &str) {
    frame.render_widget(Paragraph::new(text).style(Style::new().add_modifier(Modifier::DIM)), area);
}

fn file_line(row: &Row, width: usize) -> Line<'static> {
    let mark = match row.folder {
        Some(true) => "▾ ",
        Some(false) => "▸ ",
        None => "  ",
    };
    let slash = if row.folder.is_some() { "/" } else { "" };
    let name = format!("{}{mark}{}{slash}", "  ".repeat(row.depth), safe(&row.name));
    let modified = row.modified.map(DateTime::from_timestamp_nanos).map(local_time);
    let detail = match modified {
        Some(time) => {
            let current = if row.current_only { "current only  " } else { "" };
            format!("{current}{:>9}  {}", size::format(row.bytes), time.format("%Y-%m-%d %H:%M"))
        }
        None => format!("{:>9}  {:>16}", size::format(row.bytes), files(row.files)),
    };
    // The name matters most, so the details go when there is no room for both.
    let room = width.saturating_sub(detail.chars().count() + 2);
    if room < 20 {
        return cut(&name, width).into();
    }
    Line::from(vec![
        Span::raw(format!("{:<room$}  ", cut(&name, room))),
        Span::styled(detail, Style::new().add_modifier(Modifier::DIM)),
    ])
}

/// What the chosen snapshot holds, as `chronocopy snapshots` counts it.
fn snapshot_info(frame: &mut Frame, area: Rect, snapshot: Option<&SnapshotInfo>) {
    let title = match snapshot {
        Some(snapshot) => format!(" Snapshot {} ", snapshot.index),
        None => " Snapshot ".into(),
    };
    let inner = boxed(frame, area, title, false);
    if let Some(snapshot) = snapshot {
        let lines = [
            ("files", number(snapshot.files as u64)),
            ("size", size::format(snapshot.bytes)),
            ("new", size::format(snapshot.new_bytes)),
        ]
        .map(|(label, value)| Line::from(format!("{label:<5} {value:>10}")));
        frame.render_widget(Paragraph::new(lines.to_vec()), inner);
    }
}

fn browse(frame: &mut Frame, area: Rect, app: &mut App) {
    let left = (area.width * 2 / 5).min(41);
    let [top, bottom] = Layout::vertical([Constraint::Fill(3), Constraint::Fill(1)]).areas(area);
    let columns = Layout::horizontal([Constraint::Length(left), Constraint::Fill(1)]);
    let [snapshots_area, files_area] = columns.areas(top);
    let [info_area, versions_area] = columns.areas(bottom);

    let focused = app.focus == Focus::Snapshots && app.modal.is_none();
    let inner = boxed(frame, snapshots_area, " Snapshots ".into(), focused);
    let snapshots = &app.snapshots;
    let mut cursor = app.snapshot;
    list(frame, inner, &mut cursor, snapshots.len(), focused, |i, width| {
        let snapshot = &snapshots[snapshots.len() - 1 - i];
        let time = snapshot.time.format("%Y-%m-%d %H:%M");
        cut(&format!("{:<4} {time} {:>9}", snapshot.index, size::format(snapshot.bytes)), width).into()
    });
    app.snapshot = cursor;

    snapshot_info(frame, info_area, app.snapshots.iter().rev().nth(app.snapshot.at));

    let focused = app.focus == Focus::Versions && app.modal.is_none();
    let title = match &app.versions_of {
        Some(path) => format!(" Versions of {} ", safe(path.rsplit('/').next().unwrap_or(path))),
        None => " Versions ".into(),
    };
    let inner = boxed(frame, versions_area, title, focused);
    if app.versions_of.is_none() {
        hint(frame, inner, "Choose a file.");
    }
    let versions = &app.versions;
    let mut cursor = app.version;
    list(frame, inner, &mut cursor, versions.len(), focused, |i, width| {
        let row = &versions[i];
        let number = row.ver.map(|n| format!("~{n}")).unwrap_or_default();
        let change = match row.change {
            Event::NoLongerBackedUp => "dropped",
            change => change.label(),
        };
        let size = row.file.as_ref().map(|file| size::format(file.size)).unwrap_or_default();
        let text = format!("{number:<4}{} {change:<8} {size:>9}", row.time.format("%y-%m-%d %H:%M"));
        let line = Line::from(cut(&text, width));
        // Nothing to restore from this row.
        if row.restorable { line } else { line.dim() }
    });
    app.version = cursor;

    let focused = app.focus == Focus::Files && app.modal.is_none();
    let title = if app.deleted { " Deleted files " } else { " Files " };
    let inner = boxed(frame, files_area, title.into(), focused);
    if app.tree.rows().is_empty() {
        let text = match (app.snapshots.is_empty(), app.deleted) {
            (true, _) => "Nothing loaded.",
            (false, true) => "This snapshot keeps no deleted files. D shows the files again.",
            (false, false) => "This snapshot has no files.",
        };
        hint(frame, inner, text);
    }
    let rows = app.tree.rows();
    let mut cursor = app.file;
    list(frame, inner, &mut cursor, rows.len(), focused, |i, width| file_line(&rows[i], width));
    app.file = cursor;
}

/// The text of a view, or the progress of the job that is making it.
fn output(frame: &mut Frame, area: Rect, text: &mut Pane, running: Option<&Running>, empty: &str) {
    match running {
        Some(running) => progress(frame, area, running),
        None if text.lines.is_empty() => hint(frame, area, empty),
        None => pane(frame, area, text),
    }
}

fn views(frame: &mut Frame, area: Rect, app: &mut App) {
    let plain = app.modal.is_none();
    match app.tab {
        Tab::Browse => browse(frame, area, app),
        Tab::Status => {
            let inner = boxed(frame, area, " Status ".into(), plain);
            let running = app.running.as_ref().filter(|running| running.job == Job::Status);
            output(frame, inner, &mut app.status, running, "R reads the status.");
        }
        Tab::Backup => {
            let inner = boxed(frame, area, " Backup ".into(), plain);
            let running = app.running.as_ref().filter(|running| matches!(running.job, Job::Diff | Job::Backup));
            let empty = "d shows what the next backup would copy, b runs it.";
            output(frame, inner, &mut app.backup, running, empty);
        }
        Tab::Log => {
            let [top, bottom] = Layout::vertical([Constraint::Fill(3), Constraint::Fill(2)]).areas(area);
            let inner = boxed(frame, top, " Scheduled runs ".into(), plain && !app.on_check);
            pane(frame, inner, &mut app.log);
            let inner = boxed(frame, bottom, " Check ".into(), plain && app.on_check);
            let running = app.running.as_ref().filter(|running| matches!(running.job, Job::Check { .. }));
            let empty = "c checks that every stored file is there, C reads and verifies each one.";
            output(frame, inner, &mut app.check, running, empty);
        }
    }
}

fn footer(frame: &mut Frame, area: Rect, app: &App) {
    let [state, keys] = Layout::vertical([Constraint::Length(1); 2]).areas(area);
    let line = match &app.running {
        Some(running) => {
            let live = running.status.as_deref().map_or("", str::trim_start);
            let notice = if app.notice.is_empty() { live } else { &app.notice };
            Line::from(vec![
                Span::styled(format!("● {}  ", running.job.label()), Style::new().fg(ACCENT)),
                notice.into(),
            ])
        }
        None => app.notice.as_str().into(),
    };
    frame.render_widget(Paragraph::new(line), state);
    let own = match app.tab {
        Tab::Browse => "Tab panel  Enter open  r restore  D deleted  R reload",
        Tab::Status => "R reload",
        Tab::Backup => "d diff  b back up",
        Tab::Log => "Tab panel  c quick check  C full check  R reload",
    };
    let stop = if app.running.is_some() { "  Esc stop" } else { "" };
    hint(frame, keys, &format!("{own}{stop}  ? help  q quit"));
}

/// An empty box in the middle of the screen.
fn popup(frame: &mut Frame, width: u16, height: u16, title: &str) -> Rect {
    let area = frame.area().centered(Constraint::Max(width), Constraint::Max(height));
    frame.render_widget(Clear, area);
    boxed(frame, area, format!(" {title} "), true)
}

const HELP: &str = "1-4        views
Tab        next panel
j k ↑ ↓    move; PgUp PgDn g G jump
Enter l →  open a folder
h ←        close it, or go up
r          restore the chosen file, folder, source or version
D          the snapshot's kept deleted files, and back
d          (Backup) what the next backup would copy
b          (Backup) back up now
c C        (Log & check) quick or full check
R          read again, or connect again
Esc        stop the running command
q          quit

cleanup and purge delete from the NAS and stay on the command line.";

fn dialog(frame: &mut Frame, dialog: &mut Dialog, running: Option<&Running>, when: &str) {
    let height = if dialog.step == Step::Target { 9 } else { frame.area().height * 4 / 5 };
    let inner = popup(frame, frame.area().width * 9 / 10, height, "Restore");
    let [head, body, foot] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
    let deleted = if dialog.restore.deleted { ", deleted files" } else { "" };
    let what = vec![Line::from(safe(&dialog.restore.path).into_owned()).bold(), format!("{when}{deleted}").into()];
    frame.render_widget(Paragraph::new(what), head);
    let keys = match dialog.step {
        Step::Target => {
            let replace = if dialog.restore.overwrite { "x" } else { " " };
            // The end of the folder is where the typing happens.
            let room = (body.width as usize).saturating_sub(15);
            let typed: Vec<char> = dialog.input.chars().collect();
            let shown: String = typed[typed.len().saturating_sub(room)..].iter().collect();
            let lines = vec![
                Line::default(),
                Line::from(vec!["Into folder: ".into(), safe(&shown).into_owned().bold(), "█".into()]),
                format!("[{replace}] replace files that exist there (Tab)").into(),
            ];
            frame.render_widget(Paragraph::new(lines), body);
            "Enter: see what would be restored   Esc: cancel"
        }
        Step::Preview | Step::Restoring => {
            if let Some(running) = running {
                progress(frame, body, running);
            }
            "Esc: stop"
        }
        Step::Confirm => {
            pane(frame, body, &mut dialog.pane);
            "y: restore   n: cancel   j k: scroll"
        }
        Step::Done => {
            pane(frame, body, &mut dialog.pane);
            "Enter: close   j k: scroll"
        }
    };
    hint(frame, foot, keys);
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [tabs, body, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1), Constraint::Length(2)]).areas(frame.area());
    let names = Tab::ALL.iter().enumerate().map(|(i, (tab, name))| {
        let text = format!(" {} {name} ", i + 1);
        let chosen = Style::new().fg(ACCENT).add_modifier(Modifier::REVERSED);
        Span::styled(text, if *tab == app.tab { chosen } else { Style::new() })
    });
    frame.render_widget(Paragraph::new(Line::from(names.collect::<Vec<_>>())), tabs);
    views(frame, body, app);
    footer(frame, bottom, app);

    // The snapshot that the dialog is about, which a reload cannot change under it.
    let when = match &app.modal {
        Some(Modal::Restore(open)) => {
            let time = local_time(open.restore.snapshot.time());
            format!("as of the snapshot of {}", time.format("%Y-%m-%d %H:%M"))
        }
        _ => String::new(),
    };
    match &mut app.modal {
        None => {}
        Some(Modal::Help) => {
            let inner = popup(frame, 71, HELP.lines().count() as u16 + 2, "Keys");
            frame.render_widget(Paragraph::new(HELP), inner);
        }
        Some(Modal::ConfirmBackup) => {
            let inner = popup(frame, 40, 3, "Backup");
            frame.render_widget(Paragraph::new("Back up now?   y: yes   n: no"), inner);
        }
        Some(Modal::ConfirmQuit) => {
            let inner = popup(frame, 46, 3, "Quit");
            frame.render_widget(Paragraph::new("Stop the running command and quit? y / n"), inner);
        }
        Some(Modal::Restore(open)) => dialog(frame, open, app.running.as_ref(), &when),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend, crossterm::event::KeyCode};

    use super::*;
    use crate::cli::tui::app::{
        Reply,
        tests::{loaded, press},
    };

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        app.sync_tree();
        app.sync_versions();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize);
        rows.map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>() + "\n").collect()
    }

    #[test]
    fn browse_shows_snapshots_files_and_versions() {
        let mut app = loaded();
        press(&mut app, &[KeyCode::Tab, KeyCode::Down]);
        let screen = screen(&mut app, 100, 24);
        for text in ["1 Browse", "Snapshots", "~0 ", "▾ docs/", "notes.txt", "Versions of notes.txt", "modified"] {
            assert!(screen.contains(text), "{text}:\n{screen}");
        }
    }

    #[test]
    fn browse_describes_the_chosen_snapshot() {
        let mut app = loaded();
        let newest = screen(&mut app, 100, 24);
        for text in ["Snapshot ~0 ", "files          1", "size         2 B", "new          2 B"] {
            assert!(newest.contains(text), "{text}:\n{newest}");
        }
        press(&mut app, &[KeyCode::Down]);
        let older = screen(&mut app, 100, 24);
        for text in ["Snapshot ~1 ", "files          2", "size         4 B", "new          4 B"] {
            assert!(older.contains(text), "{text}:\n{older}");
        }
    }

    #[test]
    fn every_view_and_popup_draws_on_a_small_screen() {
        let mut app = loaded();
        for keys in [&[KeyCode::Char('2')][..], &[KeyCode::Char('3')], &[KeyCode::Char('b')], &[KeyCode::Char('n')]] {
            press(&mut app, keys);
            screen(&mut app, 40, 10);
            screen(&mut app, 1, 1);
        }
        app.on_reply(Reply::Report { text: "Local sources".into(), warnings: vec![] });
        press(&mut app, &[KeyCode::Char('4'), KeyCode::Char('?')]);
        assert!(screen(&mut app, 100, 24).contains("stay on the command line"));
        press(&mut app, &[KeyCode::Esc, KeyCode::Char('1'), KeyCode::Tab, KeyCode::Char('r')]);
        assert!(screen(&mut app, 100, 24).contains("Into folder: ~/chronocopy-restore"));
        screen(&mut app, 20, 6);
    }

    #[test]
    fn a_long_report_opens_at_its_total_and_long_lines_wrap() {
        let mut app = loaded();
        press(&mut app, &[KeyCode::Char('3'), KeyCode::Char('d')]);
        let long = format!("{}END", "x".repeat(150));
        let text = format!("FIRST\n{}{long}\nTo transfer: 30 files", "line\n".repeat(30));
        app.on_reply(Reply::Report { text, warnings: vec![] });
        let bottom = screen(&mut app, 60, 16);
        assert!(bottom.contains("END") && bottom.contains("To transfer"), "{bottom}");
        press(&mut app, &[KeyCode::Home]);
        assert!(screen(&mut app, 60, 16).contains("FIRST"));
    }

    #[test]
    fn a_hostile_file_name_cannot_move_the_cursor() {
        let row = Row {
            path: "docs/a".into(),
            name: "a\x1b[2J\nb".into(),
            depth: 1,
            folder: None,
            bytes: 1,
            files: 1,
            modified: Some(0),
            current_only: false,
        };
        let line = file_line(&row, 80).to_string();
        assert!(line.contains("a?[2J?b") && !line.chars().any(char::is_control), "{line:?}");
    }
}
