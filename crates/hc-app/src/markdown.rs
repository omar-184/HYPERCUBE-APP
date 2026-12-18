//! Markdown and Word files in the viewer: the text is laid out as pages on
//! the PDF thread (the preview), and the editor changes the text (a Word
//! file is edited as Markdown; what the editor does not understand stays as
//! `[[keep ...]]` lines). Save writes a Markdown file itself; a Word file is
//! saved as a copy beside it, since its unedited parts are only kept, not
//! understood. Export writes a PDF (or a web page or Word file) beside it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hc_office::docx::Docx;

use hc_office::markdown;
use hc_ui::Language;
use hc_ui::bars::Edge;
use slint::{ComponentHandle, SharedString, Timer, TimerMode};

use crate::ui::AppWindow;
use crate::{Job, file_name, language, sync_bars, with_state};

fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Whether a path is a file shown through the text editor: Markdown or Word.
pub fn is_markdown(path: &Path) -> bool {
    matches!(ext(path).as_str(), "md" | "markdown" | "docx" | "doc")
}

fn is_word(path: &Path) -> bool {
    matches!(ext(path).as_str(), "docx" | "doc")
}

/// The extension a changed copy is saved with: old Office files are saved
/// in the new format (.doc as .docx, .xls as .xlsx), never in their own.
fn copy_ext(path: &Path) -> String {
    match ext(path).as_str() {
        "doc" => "docx".into(),
        "xls" => "xlsx".into(),
        other => other.to_string(),
    }
}

/// The first free "name (changed).ext" beside a file.
pub(crate) fn copy_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let suffix = match language() {
        Language::English => "changed",
        Language::Arabic => "معدل",
    };
    (1..)
        .map(|n| {
            let tag = if n == 1 {
                suffix.to_string()
            } else {
                format!("{suffix} {n}")
            };
            dir.join(format!("{stem} ({tag}).{}", copy_ext(path)))
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{stem} ({suffix}).{}", copy_ext(path))))
}

/// Whether text reads right to left, by its first strong letter.
fn reads_rtl(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFEFC))
}

/// The open Markdown file: its text as last saved.
#[derive(Default)]
pub struct MdState {
    pub saved: String,
    /// The open Word file, as last opened or saved.
    pub word: Option<Arc<Docx>>,
    /// Edits not saved yet, kept per file for this session so leaving a
    /// file never loses them.
    pub drafts: Vec<(PathBuf, String)>,
}

/// Opens a Markdown file: shows its text (or the unsaved draft) and asks
/// the PDF thread to lay it out.
pub fn open(ui: &AppWindow, path: PathBuf) {
    let read = if ext(&path) == "doc" {
        // An old Word file: its text becomes a new Word file in memory,
        // which is what Save writes (as a .docx copy).
        std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| hc_office::legacy::doc_markdown(&b).map_err(|e| e.to_string()))
            .and_then(|md| {
                Docx::blank()
                    .with_markdown(&md, None)
                    .and_then(|b| Docx::open(&b))
                    .map_err(|e| e.to_string())
            })
            .map(|d| {
                let text = d.markdown();
                (text, Some(Arc::new(d)))
            })
    } else if is_word(&path) {
        std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| Docx::open(&b).map_err(|e| e.to_string()))
            .map(|d| {
                let text = d.markdown();
                (text, Some(Arc::new(d)))
            })
    } else {
        std::fs::read_to_string(&path)
            .map(|t| (t, None))
            .map_err(|e| e.to_string())
    };
    let (saved, word) = match read {
        Ok(t) => t,
        Err(e) => {
            let text = match language() {
                Language::English => format!("Could not open {}: {e}", file_name(&path)),
                Language::Arabic => format!("تعذّر فتح {}: {e}", file_name(&path)),
            };
            ui.set_message(text.into());
            crate::tabs::failed(ui);
            ui.set_viewing(false);
            return;
        }
    };
    let draft = with_state(|s| {
        s.md.saved = saved.clone();
        s.md.word = word.clone();
        s.md.drafts
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, t)| t.clone())
    });
    let text = draft.unwrap_or(saved);
    ui.set_md_open(true);
    ui.set_md_editing(false);
    ui.set_md_rtl(reads_rtl(&text));
    ui.set_md_text(text.clone().into());
    ui.invoke_md_select(0, 0);
    with_state(|s| {
        s.generation += 1;
        s.file = Some(path.clone());
        let _ = s.jobs.send(Job::Typeset {
            generation: s.generation,
            text,
            base: path.parent().map(Path::to_path_buf),
            refresh: false,
            word,
        });
    });
    mark_unsaved(ui);
    if ext(&path) == "doc" {
        // An old .doc file is never written; Save is ready to make the
        // .docx copy.
        ui.set_md_unsaved(true);
    }
}

/// Lays the editor's text out again, keeping the place in the pages.
fn refresh(ui: &AppWindow) {
    let text = ui.get_md_text().to_string();
    with_state(|s| {
        let base = s
            .file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let _ = s.jobs.send(Job::Typeset {
            generation: s.generation,
            text,
            base,
            refresh: true,
            word: s.md.word.clone(),
        });
    });
}

fn mark_unsaved(ui: &AppWindow) {
    let text = ui.get_md_text().to_string();
    let unsaved = with_state(|s| {
        let unsaved = text != s.md.saved;
        if let Some(path) = s.file.clone() {
            s.md.drafts.retain(|(p, _)| *p != path);
            if unsaved {
                s.md.drafts.push((path, text.clone()));
            }
        }
        unsaved
    });
    ui.set_md_unsaved(unsaved);
}

/// Called when leaving the file (home or another file).
pub fn close(ui: &AppWindow) {
    ui.set_md_open(false);
    ui.set_md_editing(false);
    ui.set_md_unsaved(false);
}

fn say(ui: &AppWindow, english: String, arabic: String) {
    // The viewer has no status line of its own; the page label carries
    // short notes for a moment.
    let text = match language() {
        Language::English => english,
        Language::Arabic => arabic,
    };
    ui.set_page_label(text.into());
}

/// Connects the Markdown callbacks.
pub fn wire(ui: &AppWindow) {
    let timer = std::rc::Rc::new(Timer::default());

    let w = ui.as_weak();
    ui.on_md_toggle_edit(move || {
        let ui = w.unwrap();
        if crate::deck::is_open() {
            crate::deck::toggle_edit(&ui);
            return;
        }
        let editing = !ui.get_md_editing();
        if editing {
            // Keep the toolbar (Preview, Save) in reach while typing.
            with_state(|s| {
                if !s.bars.pinned(Edge::Top) {
                    s.bars.toggle_pin(Edge::Top);
                }
            });
            sync_bars(&ui);
        } else {
            refresh(&ui);
        }
        ui.set_md_editing(editing);
    });

    let w = ui.as_weak();
    let t = timer.clone();
    ui.on_md_edited(move || {
        let ui = w.unwrap();
        mark_unsaved(&ui);
        ui.set_md_rtl(reads_rtl(&ui.get_md_text()));
        // The pages beside the editor follow shortly after typing stops.
        let w = ui.as_weak();
        t.start(
            TimerMode::SingleShot,
            std::time::Duration::from_millis(700),
            move || {
                if let Some(ui) = w.upgrade()
                    && ui.get_md_editing()
                {
                    refresh(&ui);
                }
            },
        );
    });

    let w = ui.as_weak();
    ui.on_md_format(move |kind| {
        let ui = w.unwrap();
        if kind == "picture" {
            let w = ui.as_weak();
            crate::dialog::FileDialog::new()
                .add_filter("Pictures", &["png", "jpg", "jpeg", "gif"])
                .pick_file(move |file| {
                    let Some(ui) = w.upgrade() else { return };
                    let alt = file
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let path = file.to_string_lossy().into_owned();
                    format(&ui, |text, _, _, cursor| {
                        markdown::insert_picture(text, cursor, &path, &alt)
                    });
                });
            return;
        }
        format(&ui, |text, start, end, cursor| match kind.as_str() {
            "bold" => markdown::toggle(text, start, end, "**"),
            "italic" => markdown::toggle(text, start, end, "*"),
            "link" => markdown::link(text, start, end),
            "table" => markdown::insert_table(text, cursor, 3, 3),
            h => {
                let level = h.trim_start_matches('h').parse().unwrap_or(0);
                let (out, at) = markdown::set_heading(text, cursor, level);
                (out, at, at)
            }
        });
    });

    let w = ui.as_weak();
    ui.on_md_save(move || {
        crate::tabs::save_in_view(&w.unwrap());
    });

    let w = ui.as_weak();
    ui.on_md_export(move || {
        let ui = w.unwrap();
        if crate::deck::is_open() {
            crate::deck::export(&ui);
            return;
        }
        let Some(path) = with_state(|s| s.file.clone()) else {
            return;
        };
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document".into());
        let word = with_state(|s| s.md.word.clone());
        let mut dialog = crate::dialog::FileDialog::new().add_filter("PDF", &["pdf"]);
        if word.is_none() {
            dialog = dialog
                .add_filter(
                    match language() {
                        Language::English => "Web page",
                        Language::Arabic => "صفحة ويب",
                    },
                    &["html"],
                )
                .add_filter("Word", &["docx"]);
        }
        dialog = dialog.set_file_name(format!("{stem}.pdf"));
        if let Some(dir) = path.parent() {
            dialog = dialog.set_directory(dir);
        }
        let Some(out) = dialog.save_file() else {
            return;
        };
        let text = ui.get_md_text().to_string();
        let done = match &word {
            Some(doc) => doc
                .with_markdown(&text, path.parent())
                .map_err(|e| e.to_string())
                .and_then(|b| Docx::open(&b).map_err(|e| e.to_string()))
                .and_then(|d| {
                    hc_office::convert::docx_to_pdf(&d, path.parent())
                        .and_then(|pdf| pdf.save(&out))
                        .map_err(|e| e.to_string())
                }),
            None => export(&text, &path, &out),
        };
        match done {
            Ok(()) => say(
                &ui,
                format!("Exported {}", file_name(&out)),
                format!("صُدّر {}", file_name(&out)),
            ),
            Err(e) => say(
                &ui,
                format!("Could not export: {e}"),
                format!("تعذّر التصدير: {e}"),
            ),
        }
    });
}

/// Saves the Markdown or Word file in view (a Word file as a copy the
/// first time; a new file where the person picks). False when not saved.
pub fn save(ui: &AppWindow) -> bool {
    let Some(path) = with_state(|s| s.file.clone()) else {
        return false;
    };
    let text = ui.get_md_text().to_string();
    let word = with_state(|s| s.md.word.clone());
    let written = match &word {
        Some(doc) => {
            // Saved as a copy; later saves go to the same copy.
            let usual = if path == copy_path_of(&path) {
                path.clone()
            } else {
                copy_path(&path)
            };
            let Some(out) = crate::tabs::save_target(&path, usual) else {
                return false;
            };
            doc.with_markdown(&text, path.parent())
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    std::fs::write(&out, &bytes).map_err(|e| e.to_string())?;
                    Docx::open(&bytes).map_err(|e| e.to_string())
                })
                .map(|d| {
                    let text = d.markdown();
                    with_state(|s| {
                        s.md.drafts.retain(|(p, _)| *p != path);
                        s.md.word = Some(Arc::new(d));
                        s.file = Some(out.clone());
                        s.settings.opened(&out);
                    });
                    (out, text)
                })
        }
        None => {
            let Some(out) = crate::tabs::save_target(&path, path.clone()) else {
                return false;
            };
            std::fs::write(&out, &text)
                .map(|()| {
                    if out != path {
                        with_state(|s| {
                            s.md.drafts.retain(|(p, _)| *p != path);
                            s.file = Some(out.clone());
                        });
                    }
                    (out, text.clone())
                })
                .map_err(|e| e.to_string())
        }
    };
    match written {
        Ok((out, text)) => {
            crate::tabs::saved_as(ui, &path, &out);
            if word.is_some() || out != path {
                crate::save_settings();
                ui.set_file_name(file_name(&out).into());
                // The text as the saved file reads it back.
                ui.set_md_text(text.clone().into());
            }
            with_state(|s| s.md.saved = text);
            mark_unsaved(ui);
            say(
                ui,
                format!("Saved {}", file_name(&out)),
                format!("حُفظ {}", file_name(&out)),
            );
            true
        }
        Err(e) => {
            say(
                ui,
                format!("Could not save: {e}"),
                format!("تعذّر الحفظ: {e}"),
            );
            false
        }
    }
}

/// `path` itself when it is a saved copy ("... (changed).docx"), else an
/// empty path.
pub(crate) fn copy_path_of(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if stem.ends_with("(changed)") || stem.ends_with("(معدل)") {
        path.to_path_buf()
    } else {
        PathBuf::new()
    }
}

/// Writes `text` (from the file `source`) as a PDF, a web page or a Word
/// file, by the extension of `out`.
pub fn export(text: &str, source: &Path, out: &Path) -> Result<(), String> {
    if out == source {
        return Err("pick another name".into());
    }
    let html = out
        .extension()
        .is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "html" | "htm"));
    if ext(out) == "docx" {
        let bytes = Docx::blank()
            .with_markdown(text, source.parent())
            .map_err(|e| e.to_string())?;
        return std::fs::write(out, bytes).map_err(|e| e.to_string());
    }
    if html {
        let title = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        std::fs::write(out, markdown::to_html(text, &title)).map_err(|e| e.to_string())
    } else {
        hc_office::convert::markdown_to_pdf(text, source.parent())
            .and_then(|doc| doc.save(out))
            .map_err(|e| e.to_string())
    }
}

/// The note shown on Home when a file cannot be laid out.
pub fn failed(path: &Path, e: &str) -> SharedString {
    match language() {
        Language::English => format!("Could not show {}: {e}", file_name(path)),
        Language::Arabic => format!("تعذّر عرض {}: {e}", file_name(path)),
    }
    .into()
}

/// Changes the editor's text with `edit(text, selection start, selection
/// end, cursor)`, which gives the new text and the new selection.
fn format(ui: &AppWindow, edit: impl FnOnce(&str, usize, usize, usize) -> (String, usize, usize)) {
    let text = ui.get_md_text().to_string();
    let cursor = usize::try_from(ui.get_md_cursor()).unwrap_or(0);
    let anchor = usize::try_from(ui.get_md_anchor()).unwrap_or(0);
    let (start, end) = (anchor.min(cursor), anchor.max(cursor));
    let (out, a, c) = edit(&text, start, end, cursor);
    ui.set_md_text(out.into());
    ui.invoke_md_select(i32::try_from(a).unwrap_or(0), i32::try_from(c).unwrap_or(0));
    ui.invoke_md_edited();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_pdf_and_web_page_beside_the_file() {
        let dir = std::env::temp_dir().join(format!("hc-app-md-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("notes.md");
        let text = "# عنوان\n\nHaemoglobin **12.0** g/dL.\n";
        std::fs::write(&src, text).unwrap();
        export(text, &src, &dir.join("notes.pdf")).unwrap();
        export(text, &src, &dir.join("notes.html")).unwrap();
        export(text, &src, &dir.join("notes.docx")).unwrap();
        let word = Docx::open(&std::fs::read(dir.join("notes.docx")).unwrap()).unwrap();
        assert!(
            word.markdown()
                .starts_with("# عنوان\n\nHaemoglobin **12.0** g/dL.")
        );
        assert!(export(text, &src, &src).is_err());
        let d = hc_pdf::Document::open(&dir.join("notes.pdf")).unwrap();
        assert!(d.page_text(1).unwrap().contains("Haemoglobin"));
        let html = std::fs::read_to_string(dir.join("notes.html")).unwrap();
        assert!(html.contains("<h1 dir=\"auto\">عنوان</h1>"));
        assert!(is_markdown(&src) && !is_markdown(&dir.join("notes.pdf")));
        assert!(is_word(&dir.join("a.docx")));
        assert!(reads_rtl("# عنوان") && !reads_rtl("# Title"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
