use std::cell::Cell;
use vn_core::model::*;
use vn_studio::production::*;

struct FakeCloud {
    requests: Cell<usize>,
    interrupt: Cell<bool>,
}
impl Cloud for FakeCloud {
    fn text(&self, system: &str, _: &str) -> Result<String, String> {
        self.requests.set(self.requests.get() + 1);
        Ok(if system == vn_core::draft::SYSTEM_PROMPT {
            r#"{"scenes":[{"key":"start","name":"Берег","lines":[{"speaker":"Аня","text":"Я здесь"}],"choices":[{"text":"Ответить","goto":"end"},{"text":"Уйти","goto":"end"}]},{"key":"end","name":"Дом","lines":[{"text":"Утро"}],"ending":"Дом"}]}"#
        } else if system == DIRECTOR {
            r#"{"background":"Море","pause":0.3,"expression":"neutral"}"#
        } else { "Аня ждёт на берегу." }.into())
    }
    fn asset(&self, kind: Media, _: &str) -> Result<Vec<u8>, String> {
        self.requests.set(self.requests.get() + 1);
        if kind == Media::Voice && self.interrupt.replace(false) {
            return Err("пауза".into());
        }
        Ok(vec![1, 2, 3])
    }
}
#[test]
fn interrupted_production_resumes_and_manual_changes_survive_rebuild() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let base = vn_store::project::create(dir, "Берег").unwrap();
    let brief = Brief {
        source: "Рукопись".into(),
        facts: "Аня — врач".into(),
        ..Default::default()
    };
    let cloud = FakeCloud {
        requests: Cell::new(0),
        interrupt: Cell::new(true),
    };
    let mut log = |_| {};
    assert!(produce(dir, base.clone(), &brief, "test", &cloud, &mut log).is_err());
    let mut story = produce(dir, base, &brief, "test", &cloud, &mut log).unwrap();
    let used = story.assets_used();
    assert!(used.iter().all(|p| dir.join(p).is_file()));
    assert!(used.iter().any(|p| p.ends_with(".mp3")));
    let EventKind::Say { text, .. } = &mut story.scenes[0]
        .events
        .iter_mut()
        .find(|e| matches!(e.kind, EventKind::Say { .. }))
        .unwrap()
        .kind
    else {
        unreachable!()
    };
    *text = "Слова автора".into();
    let before = story.clone();
    let requests = cloud.requests.get();
    story = produce(dir, story, &brief, "test", &cloud, &mut log).unwrap();
    assert_eq!(before.scenes[0].id, story.scenes[0].id);
    assert_eq!(requests + 1, cloud.requests.get(), "обновляется только изменённая озвучка");
    let requests = cloud.requests.get();
    assert_eq!(produce(dir, story.clone(), &brief, "test", &cloud, &mut log).unwrap(), story);
    assert_eq!(requests, cloud.requests.get());
    verify(dir, &story).unwrap();
    let web = vn_store::export::export_web(dir, &story).unwrap();
    assert!(web.join("index.html").exists());
}

#[test]
fn second_author_releases_a_new_route_from_a_portable_project() {
    use vn_core::{
        draft,
        runtime::{Pending, Runtime},
    };
    let tmp = tempfile::tempdir().unwrap();
    let original = tmp.path().join("original");
    let base = vn_store::project::create(&original, "Море").unwrap();
    let brief = Brief {
        source: "Исходный текст".into(),
        facts: "Аня — врач".into(),
        ..Default::default()
    };
    let cloud = FakeCloud {
        requests: Cell::new(0),
        interrupt: Cell::new(false),
    };
    let game = produce(&original, base, &brief, "test", &cloud, &mut |_| {}).unwrap();
    vn_store::project::save(&original, &game).unwrap();
    vn_store::fsutil::write_json(&original.join(BRIEF), &brief).unwrap();
    std::fs::write(original.join("assets/backgrounds/author.png"), b"unused source").unwrap();
    let archive = tmp.path().join("author.zip");
    archive_project(&original, &archive).unwrap();
    let other = tmp.path().join("other");
    zip::ZipArchive::new(std::fs::File::open(archive).unwrap())
        .unwrap()
        .extract(&other)
        .unwrap();
    assert!(other.join("assets/backgrounds/author.png").exists());
    assert!(!other.join("production/cache").exists());
    assert_eq!(load_brief(&other).unwrap(), brief);
    let mut updated = vn_store::project::load(&other).unwrap().story;
    let source = updated.scenes[0].id.clone();
    assert!(route_context(&updated, &updated.scenes[1], &brief).contains("Я здесь"));
    let mut old = Runtime::new(game);
    for _ in 0..20 {
        if old.pending() == &Pending::Choice {
            break;
        }
        old.advance();
    }
    assert_eq!(old.pending(), &Pending::Choice);
    let save = old.save(100);
    let extra = draft::parse_draft(
        r#"{"scenes":[{"key":"b","name":"Вторая глава","lines":[{"text":"Снова вместе."}],"ending":"Продолжение"}]}"#,
    )
    .unwrap();
    draft::attach_branch(&mut updated, &source, "Вторая глава", &extra).unwrap();
    updated.meta.story_version += 1;
    let web = vn_store::export::export_web(&other, &updated).unwrap();
    let shipped: Story = serde_json::from_slice(&std::fs::read(web.join("story.json")).unwrap()).unwrap();
    let (mut player, _) = Runtime::restore(shipped, save).unwrap();
    let choice = player
        .options()
        .into_iter()
        .find(|o| o.text == "Вторая глава")
        .unwrap()
        .id
        .clone();
    assert!(player.choose(&choice));
    player.advance();
    assert_eq!(player.pending(), &Pending::Ended("Продолжение".into()));
}

#[test]
fn sequel_and_editor_get_only_the_selected_timeline_and_stage_instructions() {
    use vn_core::draft;
    use vn_studio::{instructions, routes};
    let mut s = Story::new("Два исхода");
    let input = r#"{"scenes":[{"key":"a","name":"Выбор","choices":[{"text":"Верить","goto":"b"},{"text":"Уйти","goto":"c"}]},{"key":"b","name":"Лес","lines":[{"text":"Секрет леса"}],"ending":"Лес"},{"key":"c","name":"Море","lines":[{"text":"Секрет моря"}],"ending":"Море"}]}"#;
    draft::apply_draft(&mut s, &draft::parse_draft(input).unwrap());
    let paths = routes::explore(&s, None).unwrap().paths;
    assert_eq!(paths.len(), 2);
    let mut b = Brief::default();
    b.instructions.insert("audit".into(), "Проверь долг Алисы".into());
    b.route_facts.insert(paths[0].key.clone(), "Алиса вернула долг".into());
    struct Reviewer(std::cell::RefCell<Vec<String>>);
    impl Cloud for Reviewer {
        fn text(&self, system: &str, prompt: &str) -> Result<String, String> {
            self.0.borrow_mut().push(prompt.to_string());
            if system == draft::SYSTEM_PROMPT {
                Ok(r#"{"scenes":[{"key":"sequel","name":"Глава","lines":[{"text":"Дальше"}],"ending":"Финал"}]}"#.into())
            } else {
                Ok("Сводка".into())
            }
        }
        fn asset(&self, _: Media, _: &str) -> Result<Vec<u8>, String> {
            unreachable!()
        }
    }
    let cloud = Reviewer(Default::default());
    routes::audit(&paths, &b, &cloud).unwrap();
    {
        let prompts = cloud.0.borrow();
        assert!(prompts[0].contains("Секрет леса") && !prompts[0].contains("Секрет моря"));
        assert!(prompts[1].contains("Секрет моря") && !prompts[1].contains("вернула долг"));
        assert!(prompts.iter().all(|p| p.contains("Проверь долг Алисы")));
    }
    let (part, brief) = routes::sequel(&s, &paths, &b, &cloud).unwrap();
    assert_ne!(part.meta.id, s.meta.id);
    assert_eq!(brief.canon.len(), 2);
    assert_eq!(routes::explore(&part, None).unwrap().paths.len(), 2);
    let tmp = tempfile::tempdir().unwrap();
    let created = routes::write_sequel(tmp.path(), tmp.path(), &part, &brief).unwrap();
    assert_eq!(vn_store::project::load(&created).unwrap().story, part);
    assert_eq!(instructions::ALL.len(), 13);
}

#[test]
fn author_instructions_reach_the_matching_generation_stages() {
    use std::cell::RefCell;
    use vn_studio::instructions;
    #[derive(Default)]
    struct Spy {
        inputs: RefCell<Vec<String>>,
    }
    impl Cloud for Spy {
        fn text(&self, system: &str, input: &str) -> Result<String, String> {
            self.inputs.borrow_mut().push(input.into());
            Ok(if system == vn_core::draft::SYSTEM_PROMPT {
                r#"{"scenes":[{"key":"a","name":"Море","lines":[{"speaker":"Яна","text":"Жду."}],"ending":"Дом"}]}"#
            } else if system == DIRECTOR {
                r#"{"background":"берег","pause":0.3,"expression":"Основной"}"#
            } else {
                "План"
            }
            .into())
        }
        fn asset(&self, _: Media, input: &str) -> Result<Vec<u8>, String> {
            self.inputs.borrow_mut().push(input.into());
            Ok(vec![1])
        }
        fn speech(&self, text: &str, _: &str, instructions: &str) -> Result<Vec<u8>, String> {
            assert_eq!(text, "Жду.");
            self.inputs.borrow_mut().push(instructions.into());
            Ok(vec![2])
        }
        fn ambience_enabled(&self) -> bool {
            true
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let cloud = Spy::default();
    let mut b = Brief {
        source: "Море".into(),
        ..Default::default()
    };
    for guide in instructions::ALL {
        b.instructions.insert(guide.0.into(), format!("Автор [{}]", guide.0));
    }
    produce(tmp.path(), Story::new("Море"), &b, "spy", &cloud, &mut |_| {}).unwrap();
    let inputs = cloud.inputs.borrow();
    for id in ["plan", "script", "stage", "portrait", "background", "speech", "ambience"] {
        assert_eq!(
            inputs.iter().filter(|s| s.contains(&format!("Автор [{id}]"))).count(),
            1,
            "{id}"
        );
    }
}
