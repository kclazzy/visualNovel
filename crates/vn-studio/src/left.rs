//! Левая панель: сцены и главы, персонажи, ресурсы, переменные, настройки проекта.
use crate::app::{Confirm, Dragged, LeftTab, Project, Tab, ACCENT};
use crate::ops;
use crate::widgets::{self, pick, pick_opt, row, Lists};
use egui::{RichText, Sense, Ui};
use vn_core::model::*;
use vn_core::templates::{duplicate_chapter, duplicate_scene};
use vn_store::project::AssetKind;

fn matches(name: &str, search: &str) -> bool {
    search.trim().is_empty() || name.to_lowercase().contains(&search.trim().to_lowercase())
}

fn scenes_tab(ui: &mut Ui, p: &mut Project) {
    ui.horizontal(|ui| {
        if ui.button("+ Сцена").clicked() {
            let mut scene = Scene::new(&format!("Сцена {}", p.story.scenes.len() + 1));
            scene.chapter = p.current_scene().and_then(|s| s.chapter.clone());
            p.select(Some(scene.id.clone()), None);
            p.story.scenes.push(scene);
            ops::auto_layout(&mut p.story, false);
        }
        if ui.button("+ Глава").clicked() {
            p.story.chapters.push(Chapter { id: ChapterId::new("chp"), name: format!("Глава {}", p.story.chapters.len() + 1) });
        }
    });
    ui.add(egui::TextEdit::singleline(&mut p.search).desired_width(f32::INFINITY).hint_text("Поиск сцен"));
    let mut groups: Vec<(Option<ChapterId>, String)> = p.story.chapters.iter().map(|c| (Some(c.id.clone()), c.name.clone())).collect();
    let known: Vec<ChapterId> = p.story.chapters.iter().map(|c| c.id.clone()).collect();
    if groups.is_empty() || p.story.scenes.iter().any(|s| s.chapter.as_ref().is_none_or(|c| !known.contains(c))) {
        groups.push((None, if groups.is_empty() { "Сцены".into() } else { "Без главы".into() }));
    }
    let start = p.story.meta.start_scene.clone();
    let mut action: Option<(&str, SceneId)> = None;
    let mut chapter_action: Option<(&str, ChapterId)> = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (chapter, title) in &groups {
            ui.horizontal(|ui| {
                match chapter.as_ref().and_then(|id| p.story.chapters.iter_mut().find(|c| &c.id == id)) {
                    Some(c) => {
                        ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(150.0).frame(egui::Frame::NONE).font(egui::TextStyle::Button).text_color(ACCENT));
                        let id = c.id.clone();
                        ui.menu_button("⋯", |ui| {
                            for (name, key) in [("Дублировать главу со сценами", "dup"), ("Удалить главу…", "del")] {
                                if ui.button(name).clicked() {
                                    chapter_action = Some((key, id.clone()));
                                    ui.close();
                                }
                            }
                        });
                    }
                    None => drop(ui.label(RichText::new(title).color(ACCENT))),
                };
            });
            let in_group = |s: &Scene| match chapter {
                Some(c) => s.chapter.as_ref() == Some(c),
                None => s.chapter.as_ref().is_none_or(|c| !known.contains(c)),
            };
            let rows: Vec<(SceneId, String)> = p.story.scenes.iter().filter(|s| in_group(s) && matches(&s.name, &p.search)).map(|s| (s.id.clone(), s.name.clone())).collect();
            for (id, name) in rows {
                let label = if start.as_ref() == Some(&id) { format!("▶ {name}") } else { format!("   {name}") };
                let resp = ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| ui.add(egui::Button::selectable(p.scene.as_ref() == Some(&id), label).truncate())).inner;
                if resp.clicked() {
                    p.select(Some(id.clone()), None);
                    if p.tab != Tab::Graph {
                        p.tab = Tab::Stage;
                    }
                }
                resp.context_menu(|ui| {
                    for (name, key) in [("Дублировать", "dup"), ("Сделать начальной", "start"), ("Удалить…", "del")] {
                        if ui.button(name).clicked() {
                            action = Some((key, id.clone()));
                            ui.close();
                        }
                    }
                });
            }
            ui.add_space(4.0);
        }
    });
    match action {
        Some(("dup", id)) => {
            if let Some(new) = duplicate_scene(&mut p.story, &id) {
                ops::auto_layout(&mut p.story, false);
                p.select(Some(new), None);
            }
        }
        Some(("start", id)) => p.story.meta.start_scene = Some(id),
        Some((_, id)) => p.confirm = Some(Confirm::Scene { id, redirect: None }),
        None => {}
    }
    match chapter_action {
        Some(("dup", id)) => {
            duplicate_chapter(&mut p.story, &id);
            ops::auto_layout(&mut p.story, false);
        }
        Some((_, id)) => p.confirm = Some(Confirm::Chapter(id)),
        None => {}
    }
}

fn characters_tab(ui: &mut Ui, p: &mut Project) {
    crate::elements::button(ui, p, crate::elements::Kind::Character);
    crate::elements::button(ui, p, crate::elements::Kind::Portrait);
    if ui.button("+ Персонаж").clicked() {
        let c = Character::new(&format!("Персонаж {}", p.story.characters.len() + 1));
        p.character = Some(c.id.clone());
        p.story.characters.push(c);
    }
    ui.horizontal_wrapped(|ui| {
        let selected=p.character.as_ref().and_then(|id|p.story.character(id));
        if ui.add_enabled(selected.is_some(),egui::Button::new("Копировать персонажа")).clicked() {
            p.character_clipboard=selected.map(|c|(c.clone(),p.brief.media.voices.get(&c.name).cloned()));
        }
        if ui.add_enabled(p.character_clipboard.is_some(),egui::Button::new("Вставить персонажа")).clicked() {
            if let Some((mut c,voice))=p.character_clipboard.clone(){
                let original=c.name;
                c.name=(1..).map(|i|format!("{original} — копия {i}")).find(|n|!p.story.characters.iter().any(|c|&c.name==n)).unwrap();
                c.id=CharId::new("ch");
                if let Some(v)=voice {
                    let mut brief=p.brief.clone();
                    brief.media.voices.insert(c.name.clone(),v);
                    if let Err(e)=vn_store::fsutil::write_json(&p.dir.join(crate::production::BRIEF),&brief){p.status=e.to_string();return;}
                    p.brief=brief;
                }
                p.character=Some(c.id.clone());
                p.story.characters.push(c);
            }
        }
    });
    ui.weak("Перетащите персонажа на сцену, чтобы он появился.");
    let rows: Vec<(CharId, String, [u8; 3])> = p.story.characters.iter().map(|c| (c.id.clone(), c.name.clone(), c.color)).collect();
    for (id, name, color) in rows {
        let text = RichText::new(format!("● {name}")).color(egui::Color32::from_rgb(color[0], color[1], color[2]));
        let resp = ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| ui.add(egui::Button::selectable(p.character.as_ref() == Some(&id), text))).inner.interact(Sense::drag());
        resp.dnd_set_drag_payload(Dragged::Character(id.clone()));
        if resp.clicked() {
            p.character = Some(id);
        }
    }
    ui.separator();
    let Some(cid) = p.character.clone() else { return };
    let lists = Lists::of(&p.story, &p.files);
    let mut is_hero = p.story.wardrobe.hero.as_ref() == Some(&cid);
    let mut import = false;
    let mut delete = false;
    let Some(c) = p.story.characters.iter_mut().find(|c| c.id == cid) else { return };
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        row(ui, "Имя", |ui| {
            ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(120.0));
            ui.color_edit_button_srgb(&mut c.color).on_hover_text("Цвет имени в диалоге");
        });
        ui.add(egui::TextEdit::multiline(&mut c.description).desired_rows(2).desired_width(f32::INFINITY).hint_text("Описание (для автора и для ИИ)"));
        row(ui, "Рост на экране", |ui| ui.add(egui::Slider::new(&mut c.height, 0.3..=1.5).fixed_decimals(2)).on_hover_text("Высота спрайта в долях высоты экрана"));
        ui.checkbox(&mut is_hero, "главный герой (его одевает игрок)");
        ui.add_space(4.0);
        ui.strong("Выражения лица / варианты спрайта");
        let files = lists.assets(AssetKind::Character);
        let mut remove = None;
        for (n, e) in c.expressions.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(70.0).hint_text("название"));
                pick(ui, (&cid, n, "img"), &mut e.image, &files, "— файл —");
                if ui.small_button("✖").clicked() {
                    remove = Some(n);
                }
            });
        }
        if let Some(n) = remove {
            c.expressions.remove(n);
        }
        ui.horizontal(|ui| {
            if ui.button("+ Выражение").clicked() {
                c.expressions.push(Expression { name: format!("вид {}", c.expressions.len() + 1), image: String::new() });
            }
            import = ui.button("Импорт изображений…").on_hover_text("Каждый файл станет отдельным выражением").clicked();
        });
        ui.add_space(8.0);
        delete = ui.button("Удалить персонажа…").clicked();
        ui.weak(format!("ID: {cid}"));
    });
    if is_hero != (p.story.wardrobe.hero.as_ref() == Some(&cid)) {
        p.story.wardrobe.hero = is_hero.then(|| cid.clone());
    }
    if import {
        if let Some(paths) = rfd::FileDialog::new().add_filter("Изображения", AssetKind::Character.extensions()).pick_files() {
            let added = p.import(AssetKind::Character, &paths);
            if let Some(c) = p.story.characters.iter_mut().find(|c| c.id == cid) {
                c.expressions.extend(added.into_iter().map(|image| Expression { name: ops::asset_name(&image).rsplit_once('.').map(|(n, _)| n.to_string()).unwrap_or_default(), image }));
            }
        }
    }
    if delete {
        p.confirm = Some(Confirm::Character(cid));
    }
}

#[derive(Default)]
pub(crate) struct AssetSelection {
    paths: std::collections::BTreeSet<String>,
    anchor: Option<String>,
}

impl AssetSelection {
    fn click(&mut self, files: &[String], index: usize, toggle: bool, range: bool) {
        let path = &files[index];
        if range {
            if let Some(start) = files.iter().position(|f| Some(f) == self.anchor.as_ref()) {
                if !toggle { self.paths.clear(); }
                self.paths.extend(files[start.min(index)..=start.max(index)].iter().cloned());
                return;
            }
        }
        self.anchor = Some(path.clone());
        if !toggle { self.paths.clear(); }
        if toggle && self.paths.remove(path) { return; }
        self.paths.insert(path.clone());
    }
}

fn assets_tab(ui: &mut Ui, p: &mut Project) {
    crate::elements::button(ui, p, crate::elements::Kind::Background);
    ui.horizontal(|ui| {
        if ui.button("⟳ Обновить список").on_hover_text("Перечитать папку assets (если файлы меняли вне редактора)").clicked() {
            p.rescan();
        }
        if ui.button("Папка").on_hover_text("Открыть папку ресурсов").clicked() {
            widgets::reveal(&p.dir.join("assets"));
        }
    });
    ui.add(egui::TextEdit::singleline(&mut p.search).desired_width(f32::INFINITY).hint_text("Поиск ресурсов"));
    ui.weak("Файлы можно перетащить в окно редактора. Фон, музыку и звук — перетащить из списка на сцену.");
    ui.weak("Флажки — выбор по одному. Shift + щелчок — диапазон.");
    let used = p.story.assets_used();
    let mut import = None;
    let mut play = None;
    let ctx = ui.ctx().clone();
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for kind in AssetKind::ALL {
            let prefix = format!("{}/", kind.folder());
            let files: Vec<String> = p.files.iter().filter(|f| f.starts_with(&prefix) && matches(f, &p.search)).cloned().collect();
            let selection = p.asset_selection.entry(kind.folder()).or_default();
            selection.paths.retain(|f| p.files.contains(f));
            egui::CollapsingHeader::new(format!("{} ({})", kind.title(), files.len())).id_salt(kind.folder()).default_open(true).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("+ Импорт…").clicked() { import = Some(kind); }
                    if ui.add_enabled(!files.is_empty(), egui::Button::new("Выделить все").small()).on_hover_text("Добавить все видимые файлы этой категории").clicked() {
                        selection.paths.extend(files.iter().cloned());
                    }
                    if ui.add_enabled(!selection.paths.is_empty(), egui::Button::new("Снять выделение").small()).clicked() {
                        *selection = AssetSelection::default();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!selection.paths.is_empty(), egui::Button::new("Удалить выбранные").small()).clicked() {
                        p.confirm = Some(Confirm::Assets { kind, paths: selection.paths.iter().cloned().collect() });
                    }
                    let label = if p.search.trim().is_empty() { "Удалить все" } else { "Удалить найденные" };
                    if ui.add_enabled(!files.is_empty(), egui::Button::new(label).small()).clicked() {
                        p.confirm = Some(Confirm::Assets { kind, paths: files.clone() });
                    }
                });
                let total = selection.paths.len();
                let hidden = if p.search.trim().is_empty() { 0 } else {
                    total - files.iter().filter(|f| selection.paths.contains(*f)).count()
                };
                if hidden > 0 { ui.weak(format!("Выбрано: {total}, из них скрыто поиском: {hidden}")); }
                else { ui.weak(format!("Выбрано: {total}")); }
                for (index, f) in files.iter().enumerate() {
                    ui.push_id(f, |ui| ui.horizontal(|ui| {
                        let mut checked = selection.paths.contains(f);
                        let select_label = format!("Выбрать файл {}", &f[prefix.len()..]);
                        let checkbox = ui.checkbox(&mut checked, "").accessible_name(&select_label).on_hover_text(select_label);
                        if checkbox.changed() {
                            selection.click(&files, index, true, ui.input(|i| i.modifiers.shift));
                        }
                        if !kind.is_audio() {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 22.0), Sense::hover());
                            if let Some(tex) = p.textures.get(&ctx, f) {
                                ui.painter().image(tex.id(), rect, vn_view::draw::cover_uv(tex.size_vec2(), rect), egui::Color32::WHITE);
                            }
                        } else if ui.small_button("▶").on_hover_text("Прослушать").clicked() {
                            play = Some(f.clone());
                        }
                        let name = &f[prefix.len()..];
                        let text = if used.contains(f) { RichText::new(name) } else { RichText::new(name).weak().italics() };
                        let resp = ui.add(egui::Button::selectable(selection.paths.contains(f), text).truncate().sense(Sense::click_and_drag())).on_hover_text(if used.contains(f) { "Используется в истории" } else { "Не используется в истории" });
                        if resp.clicked() {
                            let modifiers = ui.input(|i| i.modifiers);
                            selection.click(&files, index, modifiers.command || modifiers.ctrl, modifiers.shift);
                        }
                        resp.dnd_set_drag_payload(Dragged::Asset(f.clone()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").on_hover_text("Удалить файл").clicked() {
                                p.confirm = Some(Confirm::Assets { kind, paths: vec![f.clone()] });
                            }
                        });
                    }));
                }
            });
        }
        if p.audio.update(0.0, 1.0) && ui.button("■ Остановить звук").clicked() {
            p.audio.stop_all();
        }
    });
    if let Some(f) = play {
        p.audio.stop_all();
        match std::fs::read(p.dir.join(&f)) {
            Ok(bytes) => p.audio.play_sound(bytes, 1.0),
            Err(e) => p.status = format!("Файл не читается: {e}"),
        }
    }
    if let Some(kind) = import {
        p.import_kind = kind;
        if let Some(paths) = rfd::FileDialog::new().add_filter(kind.title(), kind.extensions()).pick_files() {
            p.import(kind, &paths);
        }
    }
}

fn variables_tab(ui: &mut Ui, p: &mut Project) {
    crate::elements::button(ui, p, crate::elements::Kind::Variable);
    if ui.button("+ Переменная").clicked() {
        p.story.variables.push(VarDef { name: format!("переменная_{}", p.story.variables.len() + 1), initial: Value::Int(0), description: String::new() });
    }
    ui.weak("Переменные хранят последствия выборов: доверие, деньги, найден ли предмет. В тексте подставляются как {имя}.");
    let mut remove = None;
    let mut renamed: Option<Result<(String, String), &str>> = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let names: Vec<String> = p.story.variables.iter().map(|v| v.name.clone()).collect();
        let memory = egui::Id::unique("var-rename");
        for (n, v) in p.story.variables.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let field = ui.add(egui::TextEdit::singleline(&mut v.name).desired_width(110.0).hint_text("имя"));
                if field.gained_focus() {
                    ui.data_mut(|d| d.insert_temp(memory, (n, v.name.clone())));
                }
                if field.lost_focus() {
                    // Имя закреплено: теперь его можно разнести по событиям.
                    if let Some((_, old)) = ui.data_mut(|d| d.remove_temp::<(usize, String)>(memory)).filter(|(i, old)| *i == n && *old != v.name) {
                        v.name = v.name.trim().to_string();
                        let taken = names.iter().enumerate().any(|(i, other)| i != n && *other == v.name);
                        if v.name.is_empty() || taken {
                            v.name = old;
                            renamed = Some(Err("Имя переменной должно быть непустым и не совпадать с другими — возвращено прежнее."));
                        } else {
                            renamed = Some(Ok((old, v.name.clone())));
                        }
                    }
                }
                ui.label("=");
                widgets::value_edit(ui, &mut v.initial);
                if ui.small_button("✖").clicked() {
                    remove = Some(n);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut v.description).desired_width(f32::INFINITY).hint_text("что означает"));
            ui.separator();
        }
    });
    if let Some(n) = remove {
        p.story.variables.remove(n);
    }
    match renamed {
        Some(Ok((old, new))) => {
            let n = ops::rename_var(&mut p.story, &old, &new);
            p.status = format!("Переменная «{old}» переименована в «{new}»; исправлено событий: {n}");
        }
        Some(Err(e)) => p.status = e.into(),
        None => {}
    }
}

fn project_tab(ui: &mut Ui, p: &mut Project) {
    let lists = Lists::of(&p.story, &p.files);
    let m = &mut p.story.meta;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        row(ui, "Название", |ui| ui.text_edit_singleline(&mut m.name));
        row(ui, "Автор", |ui| ui.text_edit_singleline(&mut m.author));
        ui.add(egui::TextEdit::multiline(&mut m.description).desired_rows(2).desired_width(f32::INFINITY).hint_text("Описание"));
        row(ui, "Версия", |ui| {
            ui.add(egui::TextEdit::singleline(&mut m.version).desired_width(60.0));
            ui.weak(format!("выпуск {}", m.story_version));
        });
        row(ui, "Разрешение", |ui| {
            ui.add(egui::DragValue::new(&mut m.resolution[0]).range(320..=7680));
            ui.label("×");
            ui.add(egui::DragValue::new(&mut m.resolution[1]).range(180..=4320));
        });
        ui.checkbox(&mut m.fullscreen, "запускать игру на весь экран");
        ui.separator();
        ui.strong("Текст в игре");
        row(ui, "Размер", |ui| ui.add(egui::Slider::new(&mut m.text.size, 0.02..=0.08).fixed_decimals(3)).on_hover_text("Высота шрифта в долях высоты экрана"));
        row(ui, "Цвет", |ui| ui.color_edit_button_srgb(&mut m.text.color));
        row(ui, "Скорость", |ui| ui.add(egui::Slider::new(&mut m.text.speed, 5.0..=200.0).suffix(" симв/с").fixed_decimals(0)));
        ui.separator();
        ui.strong("Обновления и сохранения игроков");
        row(ui, "Начальная сцена", |ui| pick_opt(ui, "meta-start", &mut m.start_scene, &lists.scenes, "⚠ не выбрана"));
        ui.label("Если сцена, в которой сохранился игрок, удалена и для неё не задана замена:");
        pick_opt(ui, "meta-fallback", &mut m.fallback_scene, &lists.scenes, "сообщить, что сохранение несовместимо");
        if !p.story.redirects.is_empty() {
            ui.add_space(4.0);
            ui.label("Замены удалённых сцен:");
            let mut drop_key = None;
            for (from, to) in &p.story.redirects {
                ui.horizontal(|ui| {
                    ui.weak(format!("{from} → {}", lists.scenes.iter().find(|(id, _)| id == to).map(|(_, n)| n.as_str()).unwrap_or("?")));
                    if ui.small_button("✖").clicked() {
                        drop_key = Some(from.clone());
                    }
                });
            }
            if let Some(k) = drop_key {
                p.story.redirects.remove(&k);
            }
        }
        ui.separator();
        ui.weak(format!("Папка проекта: {}", p.dir.display()));
        if ui.button("Открыть папку проекта").clicked() {
            widgets::reveal(&p.dir);
        }
    });
}

pub fn ui(ui: &mut Ui, p: &mut Project) {
    ui.horizontal_wrapped(|ui| {
        for (tab, name) in [(LeftTab::Scenes, "Сцены"), (LeftTab::Characters, "Персонажи"), (LeftTab::Assets, "Ресурсы"), (LeftTab::Variables, "Переменные"), (LeftTab::Project, "Проект")] {
            if ui.selectable_label(p.left == tab, name).clicked() {
                p.left = tab;
                p.search.clear();
            }
        }
    });
    ui.separator();
    match p.left {
        LeftTab::Scenes => scenes_tab(ui, p),
        LeftTab::Characters => characters_tab(ui, p),
        LeftTab::Assets => assets_tab(ui, p),
        LeftTab::Variables => variables_tab(ui, p),
        LeftTab::Project => project_tab(ui, p),
    }
}

#[cfg(test)]
mod asset_tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};

    #[test]
    fn delete_assets_by_selection_search_and_category() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        vn_store::project::create(dir, "Файлы").unwrap();
        let paths = ["assets/backgrounds/fog1.png", "assets/backgrounds/fog2.png", "assets/backgrounds/sun.png", "assets/music/fog.mp3"];
        for path in paths { std::fs::write(dir.join(path), b"fixture").unwrap(); }
        let mut p = Project::open(dir).unwrap();
        p.story.scenes[0].events.push(Event::new(EventKind::Background { image: paths[0].into(), fade: 0. }));
        let mut h = Harness::builder().with_context_setup(vn_view::install_fonts).with_size(egui::vec2(850.,1600.)).with_accessibility_check(false)
            .build_ui_state(|ui,p| { assets_tab(ui,p); crate::extra::confirm_window(ui.ctx(),p); },p);
        h.get_all_by_label("Удалить все").next().unwrap().click();
        h.run();
        h.get_by_label_contains("Используется в истории: 1");
        h.get_by_label("Отмена").click();
        h.run();
        assert!(paths.iter().all(|f| dir.join(f).exists()));
        h.get_by_label("Выбрать файл fog1.png").click();
        h.run();
        h.get_all_by_label("Удалить выбранные").next().unwrap().click();
        h.run();
        h.get_by_label("Удалить").click();
        h.run();
        assert!(!dir.join(paths[0]).exists());
        assert!(!h.state().story.assets_used().contains(paths[0]));
        h.state_mut().search = "fog".into();
        h.run();
        h.get_all_by_label("Удалить найденные").next().unwrap().click();
        h.run();
        h.get_by_label("Удалить").click();
        h.run();
        assert!(!dir.join(paths[1]).exists());
        assert!(dir.join(paths[2]).exists() && dir.join(paths[3]).exists());
        let unavailable = "assets/backgrounds/busy.png";
        std::fs::write(dir.join(unavailable), b"temporary").unwrap();
        h.state_mut().story.scenes[0].events.push(Event::new(EventKind::Background { image: unavailable.into(), fade: 0. }));
        h.state_mut().rescan();
        h.state_mut().search.clear();
        h.run();
        h.get_all_by_label("Удалить все").next().unwrap().click();
        h.run();
        std::fs::remove_file(dir.join(unavailable)).unwrap();
        std::fs::create_dir(dir.join(unavailable)).unwrap();
        h.get_by_label("Удалить").click();
        h.run();
        assert!(!dir.join(paths[2]).exists() && dir.join(paths[3]).exists());
        assert!(h.state().story.assets_used().contains(unavailable));
        assert!(h.state().status.contains(unavailable));
    }

    #[test]
    fn multi_select_in_each_resource_category_respects_search() {
        let tmp = tempfile::tempdir().unwrap();
        vn_store::project::create(tmp.path(), "Ресурсы").unwrap();
        let mut p = Project::open(tmp.path()).unwrap();
        for kind in AssetKind::ALL {
            for name in ["match-a", "match-b", "other"] {
                p.files.insert(format!("{}/{name}", kind.folder()));
            }
        }
        p.search = "match".into();
        let mut h = Harness::builder().with_context_setup(vn_view::install_fonts).with_size(egui::vec2(720.,1800.)).with_accessibility_check(false)
            .build_ui_state(assets_tab, p);
        for n in 0..AssetKind::ALL.len() {
            h.get_all_by_label("Выделить все").nth(n).expect("массовый выбор для каждой категории").click();
            h.run();
        }
        assert_eq!(h.get_all_by_label("Выбрано: 2").count(), 6);
        h.state_mut().search.clear();
        h.run();
        h.get_all_by_label("Снять выделение").next().unwrap().click();
        h.run();
        assert_eq!(h.get_all_by_label("Выбрано: 2").count(), 5);
        h.get_all_by_label("match-a").next().unwrap().click();
        h.run();
        h.get_all_by_label("other").next().unwrap().click_modifiers(egui::Modifiers::SHIFT);
        h.run();
        let backgrounds = AssetKind::Background.folder();
        assert_eq!(h.state().asset_selection[backgrounds].paths.len(), 3);
        h.get_all_by_label("match-b").next().unwrap().click_modifiers(egui::Modifiers::CTRL);
        h.run();
        let chosen = &h.state().asset_selection[backgrounds].paths;
        assert_eq!(chosen.len(), 2);
        assert!(!chosen.contains("assets/backgrounds/match-b"));
        h.get_all_by_label("Выбрать файл match-b").next().unwrap().click();
        h.run();
        assert_eq!(h.state().asset_selection[backgrounds].paths.len(), 3);
        h.state_mut().search = "other".into();
        h.run();
        h.get_by_label("Выбрано: 3, из них скрыто поиском: 2");
    }
}
