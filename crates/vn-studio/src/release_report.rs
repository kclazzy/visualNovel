//! Общая локальная проверка для автора и для сборки.
use crate::{
    coverage::Manuscript,
    frames,
    production::{self, Brief},
};
use std::path::Path;
use vn_core::{
    model::Story,
    validate::{validate, Severity},
};
use vn_store::{fsutil, media, project};

pub(crate) const FILE: &str = "production/release-report.txt";

pub(crate) struct Report {
    pub errors: Vec<String>,
    pub text: String,
}

impl Report {
    pub fn inspect(dir: &Path, story: &Story, brief: &Brief) -> Self {
        Self::inspect_stage(dir, story, brief, true)
    }

    pub(crate) fn inspect_stage(dir: &Path, story: &Story, brief: &Brief, require_art: bool) -> Self {
        let files = project::list_assets(dir);
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        for issue in validate(story, &files) {
            let group = if issue.severity == Severity::Error {
                &mut errors
            } else {
                &mut warnings
            };
            let name = issue.scene.as_ref().and_then(|id| story.scene(id));
            group.push(name.map_or(issue.message.clone(), |s| {
                format!("{} — {}", s.name, issue.message)
            }));
        }
        for path in story.assets_used().iter().filter(|p| files.contains(*p)) {
            if let Err(e) = media::read(dir, path) {
                errors.push(format!("{path} — {e}"));
            }
        }
        for scene in &story.scenes {
            if require_art && !scene.backgrounds.is_empty() {
                errors.push(format!(
                    "{} — остались задания на фоны. Завершите постановку.",
                    scene.name
                ));
            }
        }
        let (frames, paths) = frames::inspect_routes(story, &files);
        let routes = match paths {
            Ok(routes) => {
                errors.extend(routes.failures.iter().cloned());
                if routes.paths.is_empty() {
                    errors.push("Проверочное прохождение не достигло финала.".into());
                }
                routes.summary(story)
            }
            Err(e) => {
                errors.push(e.clone());
                e
            }
        };
        let manuscript = Manuscript::read(&brief.source);
        let missing = manuscript.unlinked(story);
        let mut text = format!(
            "{} · {}\nОшибок сборки: {}\n",
            story.meta.name,
            story.meta.version,
            errors.len()
        );
        fn section(out: &mut String, title: &str, lines: &[String]) {
            if !lines.is_empty() {
                out.push_str(&format!("\n{title}\n{}\n", lines.join("\n")));
            }
        }
        section(&mut text, "Исправить перед сборкой", &errors);
        section(&mut text, "Замечания редактору", &warnings);
        text.push_str(&format!(
            "\nРукопись · пунктов без сцены: {}\n",
            missing.len()
        ));
        if brief.source.trim().is_empty() {
            text.push_str("Рукопись не задана.\n");
        }
        section(
            &mut text,
            "Проверить привязки в разделе «Сверка с рукописью»",
            &missing,
        );
        section(
            &mut text,
            "Постановка по сценам",
            &production::scene_resources(story, &files),
        );
        let mut visible: Vec<_> = frames.frames.iter().map(|f| f.label(story)).collect();
        visible.extend(frames.notes);
        section(&mut text, "Кадры для проверки", &visible);
        text.push_str(&format!("\nПроверка игровых веток\n{routes}\n"));
        Self { errors, text }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        fsutil::write_atomic(&dir.join(FILE), self.text.as_bytes()).map_err(|e| e.to_string())
    }

    pub fn preflight(dir: &Path, story: &Story, brief: &Brief) -> Result<String, String> {
        let report = Self::inspect(dir, story, brief);
        report.save(dir)?;
        if report.errors.is_empty() {
            Ok(report.text)
        } else {
            Err(format!(
                "Сборка остановлена. {}\nПолный отчёт: {FILE}",
                report.errors.join("\n")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vn_core::model::{Event, EventKind};

    #[test]
    fn failed_build_keeps_one_report_including_editorial_omissions() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut story = project::create(dir, "Маяк").unwrap();
        let bad = "assets/backgrounds/fog.png";
        std::fs::write(dir.join(bad), b"bad png").unwrap();
        let events = &mut story.scenes[0].events;
        events.push(Event::new(EventKind::Background { image: bad.into(), fade: 0.0 }));
        events.push(Event::new(EventKind::Goto { scene: "lost".into() }));
        let brief = Brief { source: "Утром звучит колокол.".into(), ..Default::default() };
        assert!(Report::preflight(dir, &story, &brief).is_err());
        let report = std::fs::read_to_string(dir.join(FILE)).unwrap();
        for detail in [bad, "lost", "Утром звучит колокол.", "Прохождений до финала: 0"] {
            assert!(report.contains(detail), "{detail}: {report}");
        }
    }
}
