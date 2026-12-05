//! Метки исходных материалов сохраняются на сценах и переживают перестановку абзацев.
use crate::{
    app::{Project, Tab},
    production::hash,
    references::PREFIX,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Manuscript {
    pub annotated: String,
    items: Vec<Item>,
}

struct Item {
    id: String,
    section: String,
    label: String,
    image: Option<String>,
}

impl Manuscript {
    pub fn read(source: &str) -> Self {
        let mut book = Self::default();
        let mut occurrences = BTreeMap::new();
        let mut headings = Vec::<(usize, String)>::new();
        for line in source.lines() {
            let mut line = line.trim();
            if line.is_empty() || line == "===" {
                book.annotated.push_str(line);
                book.annotated.push('\n');
                if line == "===" {
                    headings.clear();
                }
                continue;
            }
            let title = line.trim_start_matches('#');
            let level = line.len() - title.len();
            if (1..=6).contains(&level) && title.starts_with(' ') {
                headings.retain(|(n, _)| *n < level);
                headings.push((level, title.trim().to_owned()));
                book.annotated.push_str(line);
                book.annotated.push('\n');
                line = title.trim();
            }
            let section = headings
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            let mut add = |value: &str, image: Option<String>| {
                let key = hash(&[&section, value]);
                let count = occurrences.entry(key.clone()).or_insert(0);
                *count += 1;
                let id = format!("src-{}-{count}", &key[..16]);
                book.annotated.push_str(&format!("[{id}] {value}\n"));
                book.items.push(Item {
                    id,
                    section: section.clone(),
                    label: value.into(),
                    image,
                });
            };
            let mut rest = line;
            let mut text = String::new();
            let mut pictures = Vec::new();
            while let Some((before, tail)) = rest.split_once(PREFIX) {
                let Some((key, after)) = tail.split_once("]]") else {
                    break;
                };
                if !crate::references::valid_key(key) {
                    break;
                }
                text.push_str(before);
                text.push(' ');
                pictures.push(key);
                rest = after;
            }
            text.push_str(rest);
            if !text.trim().is_empty() {
                add(text.trim(), None);
            }
            for key in pictures {
                add(&format!("{PREFIX}{key}]]"), Some(key.into()));
            }
        }
        book
    }

    pub fn unlinked(&self, story: &vn_core::model::Story) -> Vec<String> {
        let linked: BTreeSet<_> = story.scenes.iter().flat_map(|s| &s.source_ids).collect();
        self.items.iter().filter(|item| !linked.contains(&item.id)).map(|item| {
            let label = item.image.as_ref().map(|key| format!("Иллюстрация {}", &key[..8]));
            [item.section.as_str(), label.as_deref().unwrap_or(&item.label)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" — ")
        }).collect()
    }

    pub fn ids_in<'a>(&'a self, part: &str) -> BTreeSet<&'a str> {
        let labels: BTreeSet<_> = part
            .lines()
            .filter_map(|line| line.strip_prefix('[')?.split_once("] ").map(|(id, _)| id))
            .collect();
        self.items
            .iter()
            .map(|i| i.id.as_str())
            .filter(|id| labels.contains(id))
            .collect()
    }
}

#[derive(Default)]
pub(crate) struct Report {
    source: String,
    book: Manuscript,
    missing_only: bool,
    page: usize,
}

impl Report {
    pub fn ui(&mut self, ui: &mut egui::Ui, project: &mut Project) {
        if self.source != project.brief.source {
            self.source.clone_from(&project.brief.source);
            self.book = Manuscript::read(&self.source);
            self.page = 0;
        }
        if self.book.items.is_empty() {
            ui.label("Добавьте текст или иллюстрации в поле рукописи.");
            return;
        }
        let mut linked = BTreeMap::<&str, Vec<_>>::new();
        for scene in &project.story.scenes {
            for id in &scene.source_ids {
                linked
                    .entry(id)
                    .or_default()
                    .push((scene.id.clone(), scene.name.clone()));
            }
        }
        let missing = self
            .book
            .items
            .iter()
            .filter(|item| !linked.contains_key(item.id.as_str()))
            .count();
        ui.label(format!(
            "Пунктов и иллюстраций: {}. Без сцены: {missing}.",
            self.book.items.len()
        ));
        ui.weak(
            "Ссылка указывает сцену для проверки. Откройте её и сверьте результат с оригиналом.",
        );
        if ui
            .checkbox(&mut self.missing_only, "Только без сцены")
            .changed()
        {
            self.page = 0;
        }
        let rows: Vec<_> = self
            .book
            .items
            .iter()
            .filter(|i| !self.missing_only || !linked.contains_key(i.id.as_str()))
            .collect();
        let pages = rows.len().div_ceil(10).max(1);
        self.page = self.page.min(pages - 1);
        if pages > 1 {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.page > 0, egui::Button::new("Назад"))
                    .clicked()
                {
                    self.page -= 1;
                }
                ui.label(format!("{} / {pages}", self.page + 1));
                if ui
                    .add_enabled(self.page + 1 < pages, egui::Button::new("Далее"))
                    .clicked()
                {
                    self.page += 1;
                }
            });
        }
        let mut edit = None;
        let mut open = None;
        for i in rows.into_iter().skip(self.page * 10).take(10) {
            ui.push_id(&i.id, |ui| {
                ui.separator();
                if !i.section.is_empty() {
                    ui.weak(&i.section);
                }
                if let Some(key) = &i.image {
                    ui.label(format!("Иллюстрация · {}", &key[..8]));
                    let path = format!("{}/{key}.jpg", crate::references::FOLDER);
                    if let Some(texture) = project.textures.get(ui.ctx(), &path) {
                        ui.add(egui::Image::new(&texture).max_size(egui::vec2(180.0, 100.0)));
                    } else if !project.dir.join(&path).is_file() {
                        ui.label("Файл иллюстрации отсутствует. Импортируйте его повторно.");
                    }
                } else {
                    ui.label(&i.label);
                }
                ui.horizontal_wrapped(|ui| {
                    let targets = linked.get(i.id.as_str());
                    if let Some(targets) = targets {
                        for (id, name) in targets {
                            if ui.link(name).clicked() {
                                open = Some(id.clone());
                            }
                        }
                    } else {
                        ui.label("Без сцены");
                    }
                    if let Some(id) = &project.scene {
                        let active =
                            targets.is_some_and(|targets| targets.iter().any(|(s, _)| s == id));
                        if ui
                            .small_button(if active {
                                "Снять связь с выбранной сценой"
                            } else {
                                "Связать с выбранной сценой"
                            })
                            .clicked()
                        {
                            edit = Some((id.clone(), i.id.clone(), active));
                        }
                    }
                });
            });
        }
        if let Some((id, item, remove)) = edit {
            if let Some(scene) = project.story.scene_mut(&id) {
                if remove {
                    scene.source_ids.remove(&item);
                } else {
                    scene.source_ids.insert(item);
                }
            }
        }
        if let Some(id) = open {
            project.select(Some(id), None);
            project.tab = Tab::Stage;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};

    #[test]
    fn report_links_and_unlinks_an_omitted_paragraph() {
        let tmp = tempfile::tempdir().unwrap();
        vn_store::project::create(tmp.path(), "Порт").unwrap();
        let mut project = Project::open(tmp.path()).unwrap();
        project.brief.source = "Гавань пуста.".into();
        project.scene = Some(project.story.scenes[0].id.clone());
        let mut h = Harness::builder()
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, (report, project): &mut (Report, Project)| report.ui(ui, project),
                (Report::default(), project),
            );
        h.get_by_label_contains("Без сцены: 1");
        h.get_by_label("Связать с выбранной сценой").click();
        h.run();
        h.get_by_label_contains("Без сцены: 0");
        h.state_mut().1.save().unwrap();
        assert_eq!(
            vn_store::project::load(tmp.path()).unwrap().story.scenes[0]
                .source_ids
                .len(),
            1
        );
        h.get_by_label("Снять связь с выбранной сценой").click();
        h.run();
        h.get_by_label_contains("Без сцены: 1");
    }

    #[test]
    fn references_and_repeated_paragraphs_can_be_reviewed_independently() {
        let marker = format!("{PREFIX}{}]]", "a".repeat(64));
        let original = format!("# Порт\nСвет {marker}\nСвет");
        let book = Manuscript::read(&original);
        let moved = Manuscript::read(&format!("Другая строка\n{original}"));
        let ids = book.ids_in(&book.annotated);
        assert_eq!(ids.len(), 4);
        assert!(ids.is_subset(&moved.ids_in(&moved.annotated)));
        assert_eq!(book.items.iter().filter(|i| i.image.is_some()).count(), 1);
        assert!(Manuscript::read("# Порт\nСвет погас").items[1].id != book.items[1].id);
    }
}
