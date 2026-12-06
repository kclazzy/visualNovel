//! Редактор глазами автора: щелчки по кнопкам, проверяется то, что окажется в проекте и на диске.
mod support;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::path::Path;
use vn_core::model::*;
use vn_studio::ai_panel::Mode;
use vn_studio::app::{Confirm, NewKind, Tab};
use vn_studio::Studio;
use vn_store::project;

fn harness(tmp: &Path) -> Harness<'static, Studio> {
    let studio = Studio::new(tmp.join("config/studio.json"));
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 860.0)).with_max_steps(40).with_accessibility_check(false).with_context_setup(vn_view::install_fonts).build_ui_state(|ui, s: &mut Studio| s.ui(ui), studio);
    h.run();
    h
}

fn with_project(tmp: &Path, kind: NewKind) -> Harness<'static, Studio> {
    let mut h = harness(tmp);
    h.state_mut().create_project(&tmp.join("novel"), "Проба", kind);
    h.run();
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    h
}

fn click(h: &mut Harness<'_, Studio>, label: &str) {
    h.get_all_by_label(label).next().unwrap_or_else(|| panic!("нет элемента «{label}»")).click();
    h.run();
}

fn story<'a>(h: &'a Harness<'_, Studio>) -> &'a Story {
    &h.state().project.as_ref().expect("проект открыт").story
}

#[test]
fn welcome_screen_offers_to_create_a_project_three_ways() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = harness(tmp.path());
    click(&mut h, "  Создать новый проект  ");
    h.get_by_label_contains("Вручную");
    h.get_by_label_contains("С помощью ИИ");
    h.get_by_label_contains("Демо-проект —");
    h.state_mut().new_dialog.as_mut().unwrap().folder = tmp.path().display().to_string();
    h.run();
    click(&mut h, "Создать");
    assert_eq!(story(&h).meta.name, "Моя новелла");
    assert!(tmp.path().join("Моя_новелла/project.json").exists() || std::fs::read_dir(tmp.path()).unwrap().flatten().any(|d| d.path().join("project.json").exists()));
}

#[test]
fn author_adds_scene_and_event_undoes_and_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    click(&mut h, "+ Сцена");
    assert_eq!(story(&h).scenes.len(), 2);
    click(&mut h, "+ Событие");
    click(&mut h, "Текст автора");
    let p = h.state().project.as_ref().unwrap();
    let scene = p.current_scene().unwrap();
    assert_eq!(scene.name, "Сцена 2");
    assert!(matches!(scene.events[0].kind, EventKind::Say { speaker: None, .. }));
    assert_eq!(p.event, Some(scene.events[0].id.clone()), "новое событие выбрано для правки");
    h.step();
    click(&mut h, "↶ Отменить");
    assert!(story(&h).scenes.iter().all(|s| s.events.is_empty()), "отмена убрала событие");
    click(&mut h, "↷ Повторить");
    assert_eq!(story(&h).scenes[1].events.len(), 1);
    assert!(h.state().project.as_ref().unwrap().dirty());
    click(&mut h, "Сохранить");
    assert!(!h.state().project.as_ref().unwrap().dirty());
    assert_eq!(&project::load(&tmp.path().join("novel")).unwrap().story, story(&h), "на диске то же, что в редакторе");
}

#[test]
fn check_finds_broken_link_and_blocks_the_build() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Demo);
    click(&mut h, "✔ Проверить");
    h.get_by_label_contains("замечаний нет");
    let p = h.state_mut().project.as_mut().unwrap();
    let victim = p.story.scenes[1].id.clone();
    p.confirm = Some(Confirm::Scene { id: victim.clone(), redirect: None });
    h.run();
    click(&mut h, "Удалить");
    assert!(story(&h).scene(&victim).is_none());
    h.get_by_label_contains("Проверка: ошибок — ");
    click(&mut h, "Собрать");
    click(&mut h, "Веб-игра для телефона и компьютера (.zip)");
    let p = h.state().project.as_ref().unwrap();
    assert!(p.built.is_none() && p.status.contains("Сборка остановлена"), "{}", p.status);
    click(&mut h, "↶ Отменить");
    assert!(story(&h).scene(&victim).is_some(), "удаление сцены отменяется");
}

#[test]
fn phone_build_and_story_update_are_produced_from_the_menu() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Demo);
    h.state_mut().project.as_mut().unwrap().brief.source = "Вернуть колокол на маяк.".into();
    click(&mut h, "Собрать");
    click(&mut h, "Веб-игра для телефона и компьютера (.zip)");
    let built = h.state().project.as_ref().unwrap().built.as_ref().expect("сборка выполнена").path.clone();
    let report = std::fs::read_to_string(tmp.path().join("novel/production/release-report.txt")).unwrap();
    assert!(report.contains("Вернуть колокол на маяк.") && report.contains("Прохождений до финала"));
    for file in ["index.html", "player.js", "runtime.js", "story.json", "manifest.webmanifest", "sw.js"] {
        assert!(built.join(file).is_file(), "нет {file}");
    }
    assert!(built.with_extension("zip").is_file() || std::fs::read_dir(built.parent().unwrap()).unwrap().flatten().any(|f| f.path().extension().is_some_and(|e| e == "zip")));
    h.get_by_label_contains("Проверить на телефоне");
    click(&mut h, "Закрыть");

    click(&mut h, "Собрать");
    click(&mut h, "Выпустить обновление истории (.vnpak)…");
    h.state_mut().project.as_mut().unwrap().release.as_mut().unwrap().0 = "1.1".into();
    h.run();
    click(&mut h, "Выпустить");
    let p = h.state().project.as_ref().unwrap();
    assert_eq!((p.story.meta.story_version, p.story.meta.version.as_str()), (2, "1.1"));
    let pack = vn_store::pack::Pack::open(std::fs::read(&p.built.as_ref().expect("обновление выпущено").path).unwrap()).unwrap();
    assert_eq!((pack.manifest.story_version, pack.manifest.id.as_str()), (2, p.story.meta.id.as_str()));
    assert!(!p.dirty(), "выпущенная версия сохранена в проекте");
    let full = std::fs::read(&p.built.as_ref().unwrap().path).unwrap();
    click(&mut h, "Закрыть");

    click(&mut h, "Собрать");
    click(&mut h, "Выпустить обновление истории (.vnpak)…");
    h.get_by_label_contains("Только ресурсы").click();
    h.run();
    click(&mut h, "Выпустить");
    let p = h.state().project.as_ref().unwrap();
    assert_eq!(p.story.meta.story_version, 2, "пакет ресурсов не меняет номер выпуска");
    let assets = std::fs::read(&p.built.as_ref().expect("пакет ресурсов выпущен").path).unwrap();
    let (merged, manifest) = vn_store::pack::merge_update(full, assets).unwrap();
    assert_eq!(manifest.story_version, 2);
    assert_eq!(vn_store::pack::Pack::open(merged).unwrap().story, p.story, "игра после пакета ресурсов запускается с тем же сценарием");
}

const REPLY: &str = r#"Вот история:
```json
{"characters":[{"name":"Вера","description":"журналистка"}],
 "scenes":[
  {"key":"a","name":"Причал","lines":[{"text":"Туман."},{"speaker":"Вера","text":"Есть кто?"}],"choices":[{"text":"Ждать","goto":"b"},{"text":"Уйти","goto":"c"}]},
  {"key":"b","name":"Лодка","lines":[{"text":"Из тумана выходит лодка."}],"ending":"Встреча"},
  {"key":"c","name":"Город","lines":[{"text":"Огни города."}],"ending":"Одна"}]}
```"#;

#[test]
fn ai_draft_is_shown_first_and_added_only_on_confirmation() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Ai);
    assert_eq!(h.state().project.as_ref().unwrap().tab, Tab::Ai, "проект «с ИИ» открывается на вкладке ИИ");
    h.get_by_label("Подключение — Ollama (локально)");
    h.get_by_label_contains("Установите Ollama");
    h.state_mut().ai.receive(Ok(REPLY.into()), Mode::NewStory, None);
    h.run();
    assert_eq!(story(&h).scenes.len(), 1, "до подтверждения проект не меняется");
    click(&mut h, "✔ Добавить в проект");
    let s = story(&h);
    assert_eq!(s.scenes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["Причал", "Лодка", "Город"], "пустая стартовая сцена заменена историей");
    assert_eq!(s.meta.start_scene, Some(s.scenes[0].id.clone()));
    assert_eq!(s.characters[0].name, "Вера");
    assert!(!vn_core::validate::has_errors(&vn_core::validate::validate(s, &Default::default())), "история от ИИ проходит проверку");
    assert_eq!(vn_core::analysis::endings(s).len(), 2);

    let scene = s.scenes[0].id.clone();
    let before = s.scenes[0].events.len();
    h.state_mut().ai.receive(Ok(r#"{"scenes":[{"key":"x","name":"x","lines":[{"speaker":"Вера","text":"Подожду ещё."}]}]}"#.into()), Mode::Continue, Some(scene));
    h.run();
    h.state_mut().project.as_mut().unwrap().tab = Tab::Ai;
    h.run();
    click(&mut h, "✔ Добавить в проект");
    let events = &story(&h).scenes[0].events;
    assert_eq!(events.len(), before + 1);
    assert!(matches!(events.last().unwrap().kind, EventKind::Choice { .. }), "реплики дописаны перед выбором, а не после него");
}

#[test]
fn author_previews_a_branch_then_exports_both_routes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Ai);
    h.state_mut().ai.receive(Ok(REPLY.into()), Mode::NewStory, None);
    h.run();
    click(&mut h, "✔ Добавить в проект");
    let before = story(&h).clone();
    let source = before.scenes[0].id.clone();
    click(&mut h, "✦ ИИ");
    click(&mut h, "Добавить ветку сюжета");
    let reply = r#"{"scenes":[{"key":"d","name":"Искать маяк","lines":[{"text":"Вдали свет."}],"ending":"Маяк"}]}"#;
    h.state_mut().ai.receive(Ok(reply.into()), Mode::Branch, Some(source.clone()));
    h.run();
    assert_eq!(story(&h), &before);
    click(&mut h, "✔ Добавить в проект");
    click(&mut h, "Собрать");
    click(&mut h, "Веб-игра для телефона и компьютера (.zip)");
    h.get_by_label_contains("Сохранить ZIP игры");
    let path = &h.state().project.as_ref().unwrap().built.as_ref().unwrap().path;
    let exported: Story = serde_json::from_slice(&std::fs::read(path.join("story.json")).unwrap()).unwrap();
    let EventKind::Choice { options, .. } = &exported.scene(&source).unwrap().events.last().unwrap().kind else { panic!("нет выбора") };
    assert_eq!(options.len(), 3);
    assert_eq!(options[2].text, "Искать маяк");
    assert_eq!(options[2].goto.as_ref(), Some(&exported.scenes[3].id));
    assert_eq!(exported.scenes[1..3], before.scenes[1..3]);
}

#[test]
fn ai_failure_is_explained_and_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Ai);
    h.state_mut().ai.receive(Ok("Извините, не могу.".into()), Mode::NewStory, None);
    h.run();
    h.get_by_label_contains("нет JSON");
    assert!(h.state().ai.draft.is_none());
    assert_eq!(story(&h).scenes.len(), 1);
}

#[test]
fn unsaved_work_is_offered_back_after_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("novel");
    let mut edited = project::create(&dir, "Проба").unwrap();
    edited.scenes.push(Scene::new("Несохранённая"));
    project::write_autosave(&dir, &edited).unwrap();
    let mut h = harness(tmp.path());
    h.state_mut().open_project(&dir);
    h.run();
    assert_eq!(story(&h).scenes.len(), 1, "до ответа автора открыто сохранённое");
    click(&mut h, "Восстановить");
    assert_eq!(story(&h).scenes[1].name, "Несохранённая");
    assert!(h.state().project.as_ref().unwrap().dirty());
}

#[test]
fn preview_starts_the_game_from_the_selected_scene_and_every_tab_draws() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Demo);
    let third = story(&h).scenes[2].id.clone();
    h.state_mut().project.as_mut().unwrap().select(Some(third.clone()), None);
    h.run();
    click(&mut h, "▶ Отсюда");
    let p = h.state().project.as_ref().unwrap();
    assert_eq!(p.tab, Tab::Preview);
    assert_eq!(p.game.as_ref().unwrap().runtime().unwrap().state.scene, third);
    for tab in ["⇄ Сюжет", "Гардероб", "⚑ Концовки", "✦ ИИ", "Сцена"] {
        click(&mut h, tab);
    }
    assert!(h.state().project.as_ref().unwrap().game.is_none(), "игра не продолжает идти за пределами своей вкладки");
    for tab in ["Персонажи", "Ресурсы", "Переменные", "Проект", "Сцены"] {
        click(&mut h, tab);
    }
    click(&mut h, "⚑ Концовки");
    h.get_by_label_contains("Концовок: 4");
}

#[test]
fn hotkeys_save_undo_and_delete_the_selected_event() {
    use egui::{Key, Modifiers};
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    click(&mut h, "+ Событие");
    click(&mut h, "Концовка");
    h.step();
    assert_eq!(story(&h).scenes[0].events.len(), 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run();
    assert!(!h.state().project.as_ref().unwrap().dirty(), "Ctrl+S сохраняет");
    h.key_press(Key::Delete);
    h.run();
    assert!(story(&h).scenes[0].events.is_empty(), "Delete удаляет выбранное событие");
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(story(&h).scenes[0].events.len(), 1, "Ctrl+Z возвращает его");
    assert!(tmp.path().join("novel/backups").read_dir().unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("backup-")), "перед первым сохранением сделана резервная копия");
}

#[test]
fn renaming_a_variable_in_the_list_updates_the_story_that_uses_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Demo);
    click(&mut h, "Переменные");
    h.get_all_by_value("деньги").next().unwrap().focus();
    h.run();
    h.get_all_by_value("деньги").next().unwrap().type_text("_в_кармане");
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    let s = story(&h);
    assert!(s.variables.iter().any(|v| v.name == "деньги_в_кармане"), "{:?}", s.variables.iter().map(|v| &v.name).collect::<Vec<_>>());
    let json = serde_json::to_string(&s.scenes).unwrap();
    assert!(json.contains("деньги_в_кармане") && !json.contains("\"деньги\"") && !json.contains("{деньги}"), "события следуют за новым именем");
    assert!(!vn_core::validate::has_errors(&vn_core::validate::validate(s, &h.state().project.as_ref().unwrap().files)), "после переименования история цела");
}

#[test]
fn automatic_release_of_a_pinned_scene_preserves_author_work() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    let p = h.state_mut().project.as_mut().unwrap();
    let scene = &mut p.story.scenes[0];
    scene.events.push(Event::new(EventKind::End { title: "Финал автора".into() }));
    p.brief.locked.insert(scene.id.clone());
    let original = p.story.clone();
    h.state_mut().cfg.ai.model = "local".into();
    click(&mut h, "Производство");
    click(&mut h, "Создать игру и собрать ZIP");
    for _ in 0..100 {
        h.run();
        if h.state().project.as_ref().unwrap().built.is_some() { break }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let p=h.state().project.as_ref().unwrap();
    let web=&p.built.as_ref().expect("выпуск через вкладку Производство").path;
    assert_eq!(serde_json::from_slice::<Story>(&std::fs::read(web.join("story.json")).unwrap()).unwrap(), original);
    assert!(vn_studio::production::load_brief(&p.dir).unwrap().locked.contains(&original.scenes[0].id));
}

#[test]
fn replacing_a_hidden_api_key_and_switching_model_guides() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Ai);
    h.state_mut().cfg.ai.use_preset(6);
    h.state_mut().cfg.ai.api_key = "old-example".into();
    h.state_mut().cfg.ai.model = "sample-chat".into();
    h.run();
    h.get_by_role(egui::Role::PasswordInput);
    h.get_by_label("Показать").click_accesskit();
    h.run();
    h.get_by_label("Скрыть");
    assert!(h.query_by_role(egui::Role::PasswordInput).is_none());
    h.get_by_label("Скрыть").click_accesskit();
    h.run();
    h.get_by_role(egui::Role::PasswordInput);
    click(&mut h, "Вставить ключ");
    h.event(egui::Event::Paste("new-example".into()));
    h.run();
    assert_eq!(h.state().cfg.ai.api_key, "new-example");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.event(egui::Event::Copy);
    h.step();
    let copied = |h: &Harness<'_, Studio>| h.output().platform_output.commands.iter()
        .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if text == "new-example"));
    assert!(copied(&h), "Системный буфер получает выделенный текст скрытого поля");
    h.get_by_label("Скопировать ключ").click();
    h.step();
    assert!(copied(&h), "Кнопка копирует ключ целиком");
    h.get_by_label("Подключение — DeepSeek / sample-chat");
    h.state_mut().cfg.ai.use_preset(0);
    h.run();
    h.get_by_label("Подключение — Ollama (локально)");
    assert!(h.query_by_label("Подключение — DeepSeek / sample-chat").is_none());
}

#[test]
fn every_text_connection_displays_its_own_setup_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Ai);
    for (index, provider) in vn_studio::ai::PRESETS.iter().enumerate() {
        let ai = &mut h.state_mut().cfg.ai;
        ai.use_preset(index);
        ai.model = "chosen-id".into();
        h.run();
        h.get_by_label(&format!("Подключение — {} / chosen-id", provider.name));
        for (i, step) in provider.setup.iter().enumerate() {
            h.get_by_label(&format!("{}. {step}", i + 1));
        }
        h.get_by_label_contains("5. В разделе");
        h.get_by_label("Задания для chosen-id по этапам");
    }
}

#[test]
fn a_long_idea_keeps_the_generate_button_inside_the_window() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Ai);
    h.state_mut().project.as_mut().unwrap().brief.source = "Длинная строка рукописи.\n".repeat(1500);
    h.run();
    let button = h.get_by_label("Создать готовую игру").rect();
    assert!(button.max.y < 860.0, "Кнопка за границей окна: {button:?}");
    assert_eq!(h.state().project.as_ref().unwrap().brief.source.lines().count(),1500);
}

#[test]
fn new_story_generation_keeps_the_imported_brief_for_complete_production() {
    let tmp=tempfile::tempdir().unwrap();
    let mut h=with_project(tmp.path(),NewKind::Ai);
    h.state_mut().project.as_mut().unwrap().brief.source="# Мир\nГород".into();
    h.state_mut().project.as_mut().unwrap().brief.plan="План автора".into();
    h.state_mut().cfg.ai.model="local".into();
    h.run();
    click(&mut h,"Создать готовую игру");
    let p=h.state().project.as_ref().unwrap();
    assert_eq!(vn_studio::production::load_brief(&p.dir).unwrap().plan,"План автора");
    assert_eq!(p.tab,Tab::Production);
    assert_eq!(vn_studio::production::load_brief(&p.dir).unwrap().source,"# Мир\nГород");
}

#[test]
fn character_clipboard_creates_an_independent_cast_member() {
    let tmp=tempfile::tempdir().unwrap();
    let mut h=with_project(tmp.path(),NewKind::Manual);
    click(&mut h,"Персонажи");
    click(&mut h,"+ Персонаж");
    click(&mut h,"Копировать персонажа");
    click(&mut h,"Вставить персонажа");
    let cast=&story(&h).characters;
    assert_eq!(cast.len(),2);
    assert_ne!(cast[0].id,cast[1].id);
    assert_ne!(cast[0].name,cast[1].name);
}

#[test]
fn pasting_a_background_from_clipboard_changes_the_selected_scene() {
    let tmp=tempfile::tempdir().unwrap();
    let mut h=with_project(tmp.path(),NewKind::Manual);
    h.event(egui::Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled([64,32],egui::Color32::BLUE))));
    h.run();
    let p=h.state().project.as_ref().unwrap();
    let bg=p.story.scenes[0].events.iter().find_map(|e|match &e.kind{EventKind::Background{image,..}=>Some(image),_=>None}).unwrap();
    assert!(vn_store::media::read(&p.dir,bg).is_ok());
}

#[test]
fn variable_generator_opens_in_editor() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    click(&mut h, "Переменные");
    click(&mut h, "Создать переменную с ИИ");
    assert!(h.get_all_by_label("Подготовить черновик").next().is_some());
}

#[test]
fn artist_brief_becomes_a_conditional_image_in_both_exported_routes() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    let brief = json!({"prompt":"Маяк в красном свете","when":"свет == true"});
    let chat = json!({"choices":[{"message":{"content":brief.to_string()}}]});
    let image = include_bytes!("../../vn-store/tests/media/red.png");
    let picture = json!({"data":[{"b64_json":STANDARD.encode(image)}]});
    let (base, requests) = support::serve(vec![
        ("/v1/chat/completions", 200, chat.to_string().into_bytes()),
        (
            "/v1/images/generations",
            200,
            picture.to_string().into_bytes(),
        ),
    ]);
    let settings = &mut h.state_mut().cfg.ai;
    settings.base_url = format!("{base}/v1");
    settings.model = "painter".into();
    settings.assign_role("image");
    settings.model = "writer".into();
    let p = h.state_mut().project.as_mut().unwrap();
    let dark = "assets/backgrounds/маяк.png";
    std::fs::write(
        p.dir.join(dark),
        include_bytes!("../../vn-store/tests/media/frame.png"),
    )
    .unwrap();
    p.files.insert(dark.into());
    p.story.variables.push(VarDef {
        name: "свет".into(),
        description: "Включили маяк".into(),
        initial: Value::Bool(false),
    });
    let mut options = vec![];
    for (title, lit) in [("Оставить тёмным", false), ("Зажечь маяк", true)]
    {
        let mut option = ChoiceOption::new(title, None);
        option.effects.push(VarOp {
            var: "свет".into(),
            action: VarAction::Set,
            value: Value::Bool(lit),
        });
        options.push(option);
    }
    let bg = Event::new(EventKind::Background {
        image: dark.into(),
        fade: 0.0,
    });
    p.event = Some(bg.id.clone());
    p.story.scenes[0].events = vec![
        Event::new(EventKind::Choice {
            prompt: "Что сделать?".into(),
            options: options.clone(),
        }),
        bg,
        Event::new(EventKind::Say {
            speaker: None,
            style: TextStyle::Narration,
            text: "Так выглядит маяк.".into(),
            expression: None,
            speed: None,
            sound: None,
            look: Default::default(),
        }),
        Event::new(EventKind::End {
            title: "Маяк".into(),
        }),
    ];
    h.run();
    click(&mut h, "Ресурсы");
    click(&mut h, "Создать фон с ИИ");
    click(&mut h, "Выбрать прохождение до сцены");
    click(&mut h, "Подготовить черновик");
    click(&mut h, "Создать изображение по заданию");
    h.get_by_label("Применить к проекту").scroll_to_me();
    h.run();
    click(&mut h, "Применить к проекту");
    let log = requests.lock().unwrap();
    assert!(log[0].2.contains("Зажечь маяк") && log[0].2.contains("writer"));
    assert!(log[0].2.contains("Состояние при входе"));
    assert!(log[1].2.contains("красном свете") && log[1].2.contains("painter"));
    drop(log);
    click(&mut h, "Собрать");
    click(&mut h, "Веб-игра для телефона и компьютера (.zip)");
    let p = h.state().project.as_ref().unwrap();
    let build = &p.built.as_ref().unwrap().path;
    let exported: Story =
        serde_json::from_slice(&std::fs::read(build.join("story.json")).unwrap()).unwrap();
    for (i, option) in options.iter().enumerate() {
        let mut rt = vn_core::runtime::Runtime::new(exported.clone());
        assert!(rt.choose(&option.id));
        assert_eq!(rt.state.vars["свет"], Value::Bool(i == 1));
        let path = rt.state.stage.background.as_ref().unwrap();
        assert_eq!(
            path == dark,
            i == 0,
            "{:?} status={}",
            exported.scenes[0].events,
            p.status
        );
        if i == 1 {
            assert_eq!(std::fs::read(build.join(path)).unwrap(), image);
        }
    }
}

#[test]
fn each_text_tool_applies_its_draft_to_the_project() {
    use serde_json::json;
    for (tab, button, draft) in [
        (
            "Сцена",
            "Дополнить сцену с ИИ",
            json!({"scenes":[{"key":"s","name":"Маяк","lines":[{"text":"На берегу туман."}]}]}),
        ),
        (
            "Персонажи",
            "Создать персонажа с ИИ",
            json!({"name":"Мира","description":"Смотрительница в зелёном плаще"}),
        ),
        (
            "Переменные",
            "Создать переменную с ИИ",
            json!({"name":"свет","description":"Зажжён ли маяк","initial":false}),
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let mut h = with_project(tmp.path(), NewKind::Manual);
        let reply = json!({"choices":[{"message":{"content":draft.to_string()}}]});
        let (base, _) = support::serve(vec![(
            "/chat/completions",
            200,
            reply.to_string().into_bytes(),
        )]);
        h.state_mut().cfg.ai.base_url = base;
        h.state_mut().cfg.ai.model = "writer".into();
        click(&mut h, tab);
        click(&mut h, button);
        click(&mut h, "Подготовить черновик");
        h.get_by_label("Применить к проекту").scroll_to_me();
        h.run();
        click(&mut h, "Применить к проекту");
        let s = story(&h);
        match tab {
            "Сцена" => assert!(
                matches!(&s.scenes[0].events[0].kind, EventKind::Say{text,..} if text=="На берегу туман.")
            ),
            "Персонажи" => assert_eq!(
                s.characters[0].description,
                "Смотрительница в зелёном плаще"
            ),
            _ => assert_eq!(s.variables[0].initial, Value::Bool(false)),
        }
    }
}

#[test]
fn production_can_select_deepseek_without_opening_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    click(&mut h, "Производство");
    h.get_by_label("Провайдер для текста");
    h.get_by_value("Ollama (локально)").click();
    h.run();
    click(&mut h, "DeepSeek");
    h.get_by_label_contains("Исполнитель всех этапов — DeepSeek");
    click(&mut h,"Инструкция подключения");
    assert!(h.query_by_label("Модели по этапам").is_none());
    click(&mut h,"Одна выбранная модель для всех этапов");
    click(&mut h,"Инструкция и модели по этапам");
    h.get_by_label("Модели по этапам");
    assert_eq!(h.state().cfg.ai.for_role("script").base_url, "https://api.deepseek.com/v1");
    assert_eq!(vn_studio::config::AppConfig::load(&tmp.path().join("config/studio.json")).ai.preset, h.state().cfg.ai.preset);
}

#[test]
fn author_opens_the_missing_background_at_its_actual_event() {
    let tmp=tempfile::tempdir().unwrap();
    let mut h=with_project(tmp.path(),NewKind::Manual);
    let event=Event::new(EventKind::End{title:"Утро".into()});
    let id=event.id.clone();
    h.state_mut().project.as_mut().unwrap().story.scenes[0].events=vec![event];
    h.run();
    click(&mut h,"Производство");
    click(&mut h,"Готовность игры");
    h.get_by_label("Проверить фон на сюжетных ветках").scroll_to_me();
    h.run();
    click(&mut h,"Проверить фон на сюжетных ветках");
    for _ in 0..100 {
        if h.get_all_by_label("Показать проблемный кадр").next().is_some(){break;}
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    h.get_by_label("Показать проблемный кадр").scroll_to_me();
    h.run();
    click(&mut h,"Показать проблемный кадр");
    let p=h.state().project.as_ref().unwrap();
    assert_eq!(p.tab,Tab::Preview);
    assert_eq!(p.game.as_ref().unwrap().runtime().unwrap().state.event.as_ref(),Some(&id));
    click(&mut h,"Редактировать этот кадр");
    let p=h.state().project.as_ref().unwrap();
    assert_eq!(p.tab,Tab::Stage);
    assert_eq!(p.event.as_ref(),Some(&id));
}

#[test]
fn production_steps_are_adjacent_and_ordered_before_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let mut h = with_project(tmp.path(), NewKind::Manual);
    click(&mut h, "Производство");
    for (width, height) in [(1440.0, 860.0), (1000.0, 600.0)] {
        h.set_size(egui::vec2(width, height));
        h.run();
        let caption = h.get_by_label("Производство новеллы").rect();
        let mut previous = h.get_by_label("Импорт материалов по этапам").rect();
        for label in ["Создать план", "Создать сценарий", "Поставить сцены", "Создать игру и собрать ZIP"] {
            let button = h.get_by_label(label).rect();
            assert!(button.min.y >= previous.max.y || button.min.x >= previous.max.x, "{label}");
            assert!(button.max.y - caption.max.y < 120.0, "{label} далеко от начала вкладки");
            assert!(button.min.x >= 0.0 && button.max.x <= width, "{label} выходит за границу окна");
            previous = button;
        }
        assert!(previous.max.y < h.get_by_label("Провайдер для текста").rect().min.y);
    }
}
