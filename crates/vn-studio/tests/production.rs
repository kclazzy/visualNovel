use std::cell::Cell;
use vn_core::model::*;
use vn_studio::production::*;

fn fixture(kind: Media) -> Vec<u8> {
    match kind {
        Media::Background | Media::Portrait => include_bytes!("../../vn-store/tests/media/frame.png").to_vec(),
        Media::Voice | Media::Ambience => include_bytes!("../../vn-store/tests/media/tone.mp3").to_vec(),
    }
}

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
        Ok(fixture(kind))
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
    let input = r#"{"variables":[{"name":"долг","initial":1}],"scenes":[{"key":"a","name":"Выбор","choices":[{"text":"Верить","goto":"b","effects":[{"var":"долг","value":0}]},{"text":"Уйти","goto":"c"}]},{"key":"b","name":"Лес","lines":[{"text":"Секрет леса"}],"ending":"Лес"},{"key":"c","name":"Море","lines":[{"text":"Секрет моря"}],"ending":"Море"}]}"#;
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
    for route in routes::explore(&part,None).unwrap().paths {
        let state = routes::dossier(&route, &brief);
        let forest = route.choices.iter().any(|label| label.contains("Лес"));
        assert_eq!(state.contains("Секрет леса"), forest);
        assert_eq!(state.contains("Секрет моря"), !forest);
        assert_eq!(route.vars["долг"], Value::Int(if forest { 0 } else { 1 }));
        let mut rt = vn_core::runtime::Runtime::new(part.clone());
        assert!(rt.choose(&route.decisions[0]));
        let resumed = routes::explore(&part, Some(&rt.save(1))).unwrap();
        assert_eq!(resumed.paths.len(), 1);
        assert_eq!(resumed.paths[0].transcript.iter().filter(|(_, s)| s.contains("Дальше")).count(), 1);
        assert_eq!(routes::dossier(&resumed.paths[0], &brief).contains("Секрет леса"), forest);
        let scene = part.scene(&route.end_scene).unwrap();
        let context = route_context(&part, scene, &brief);
        assert_eq!(context.contains("Секрет леса"), forest);
        assert_eq!(context.contains("Секрет моря"), !forest);
    }
    assert_ne!(part.meta.id, s.meta.id);
    assert_eq!(brief.canon.len(), 2);
    assert_eq!(routes::explore(&part, None).unwrap().paths.len(), 2);
    let tmp = tempfile::tempdir().unwrap();
    let created = routes::write_sequel(tmp.path(), tmp.path(), &part, &brief).unwrap();
    assert_eq!(vn_store::project::load(&created).unwrap().story, part);
    let mut legacy = brief.clone();
    legacy.canon_scenes.clear();
    legacy.plan = paths.iter().map(|r| format!("{}\nСводка\n\n", r.label())).collect();
    vn_store::fsutil::write_json(&created.join(BRIEF), &legacy).unwrap();
    let reopened = vn_studio::app::Project::open(&created).unwrap();
    assert!(reopened.brief.plan.is_empty());
    assert_eq!(reopened.brief.canon_scenes, brief.canon_scenes);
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
        fn asset(&self, kind: Media, input: &str) -> Result<Vec<u8>, String> {
            self.inputs.borrow_mut().push(input.into());
            Ok(fixture(kind))
        }
        fn speech(&self, text: &str, _: &str, instructions: &str) -> Result<Vec<u8>, String> {
            assert_eq!(text, "Жду.");
            self.inputs.borrow_mut().push(instructions.into());
            Ok(fixture(Media::Voice))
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

#[test]
fn renaming_a_choice_preserves_legacy_canon_and_the_selected_history() {
    use vn_core::{draft, runtime::Runtime};
    use vn_studio::routes;
    let mut story = Story::new("Ключ");
    let input = r#"{"scenes":[{"key":"a","name":"Вход","choices":[{"text":"Дом","goto":"b"},{"text":"Сад","goto":"c"}]},{"key":"b","name":"Дом","lines":[{"text":"Ключ отдан"}],"next":"d"},{"key":"c","name":"Сад","lines":[{"text":"Ключ спрятан"}],"next":"d"},{"key":"d","name":"Общий финал","lines":[{"text":"Дверь"}],"ending":"Финал"}]}"#;
    draft::apply_draft(&mut story, &draft::parse_draft(input).unwrap());
    let mut rt = Runtime::new(story.clone());
    rt.choose(&rt.options()[0].id.clone());
    rt.advance();
    rt.advance();
    let key = serde_json::to_string(&(&rt.state.choices, &rt.state.scene, &rt.state.event)).unwrap();
    let mut b = Brief::default();
    b.route_facts.insert(key, "У героя нет ключа".into());
    let dir = tempfile::tempdir().unwrap();
    vn_store::fsutil::write_json(&dir.path().join(BRIEF), &b).unwrap();
    let brief = load_brief(dir.path()).unwrap();
    let first = story
        .scenes
        .iter_mut()
        .flat_map(|s| &mut s.events)
        .find_map(|e| match &mut e.kind {
            EventKind::Choice { options, .. } => Some(options),
            _ => None,
        })
        .unwrap();
    first[0].text = "Войти в дом".into();
    let route = &routes::explore(&story, None).unwrap().paths[0];
    assert!(routes::dossier(route, &brief).contains("У героя нет ключа"));
    let target = &story.scenes.iter().find(|s| s.name == "Общий финал").unwrap().id;
    let prefix = routes::history_at(&story, route, target, &brief).unwrap();
    assert!(prefix.contains("Ключ отдан") && !prefix.contains("Ключ спрятан"));
}

#[test]
fn manuscript_chapters_resume_with_one_request_per_unfinished_chapter() {
    use vn_studio::routes;
    struct Writer {
        calls: Cell<u32>,
        stop: Cell<bool>,
    }
    impl Cloud for Writer {
        fn asset(&self, _: Media, _: &str) -> Result<Vec<u8>, String> {
            unreachable!()
        }
        fn text(&self, _: &str, input: &str) -> Result<String, String> {
            self.calls.set(self.calls.get() + 1);
            let (name, end) = if input.contains("Сигнал второго раздела") {
                if self.stop.replace(false) {
                    return Err("Пауза".into());
                }
                ("Возвращение", "Дома")
            } else {
                ("Письмо", "NEXT_CHAPTER")
            };
            Ok(serde_json::json!({"scenes":[{"key":"a","name":name,"lines":[{"text":name}],"ending":end}]}).to_string())
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let author = Writer {
        calls: Cell::new(0),
        stop: Cell::new(true),
    };
    let brief = Brief {
        source: "Первый раздел\n===\nСигнал второго раздела".into(),
        plan: "Две главы".into(),
        ..Default::default()
    };
    let story = Story::new("Письмо");
    assert!(screenplay(tmp.path(), story.clone(), &brief, "m", &author).is_err());
    let done = screenplay(tmp.path(), story, &brief, "m", &author).unwrap();
    assert_eq!(author.calls.get(), 3);
    assert_eq!(done.chapters.len(), 2);
    let paths = routes::explore(&done, None).unwrap().paths;
    assert_eq!(paths[0].ending, "Дома");
    assert_eq!(paths[0].transcript.len(), 2);
    assert_eq!(screenplay(tmp.path(), done.clone(), &brief, "m", &author).unwrap(), done);
}

#[test]
fn complete_production_ships_cast_background_music_fx_voice_and_interface() {
    let tmp=tempfile::tempdir().unwrap();
    let dir=tmp.path();
    let base=vn_store::project::create(dir,"Город").unwrap();
    let brief=Brief{source:"Глава о городе".into(),..Default::default()};
    let cloud=FakeCloud{requests:Cell::new(0),interrupt:Cell::new(false)};
    let story=produce(dir,base,&brief,"test",&cloud,&mut |_|{}).unwrap();
    let web=vn_store::export::export_web(dir,&story).unwrap();
    let shipped:Story=serde_json::from_slice(&std::fs::read(web.join("story.json")).unwrap()).unwrap();
    for ch in &shipped.characters {assert!(web.join(&ch.expressions[0].image).is_file());}
    for sc in &shipped.scenes {
        assert!(sc.events.iter().any(|e|matches!(&e.kind,EventKind::Background{image,..} if web.join(image).is_file())));
        assert!(sc.events.iter().any(|e|matches!(&e.kind,EventKind::PlayMusic{track,..} if web.join(track).is_file())));
        assert!(sc.events.iter().any(|e|matches!(&e.kind,EventKind::Sound{file,..} if web.join(file).is_file())));
        assert!(sc.events.iter().any(|e|matches!(e.kind,EventKind::DialogBox{..})));
        for e in &sc.events {if let EventKind::Say{sound,..}=&e.kind{assert!(web.join(sound.as_ref().unwrap()).is_file());}}
    }
    assert!(std::fs::read_to_string(web.join("index.html")).unwrap().contains("id=\"choices\""));
}

#[test]
fn screenplay_consequences_survive_native_and_web_export() {
    struct Lighthouse;
    impl Cloud for Lighthouse {
        fn text(&self, system: &str, _: &str) -> Result<String, String> {
            Ok(if system==vn_core::draft::SYSTEM_PROMPT {
                r#"{"variables":[{"name":"свет","initial":false}],"scenes":[{"key":"start","name":"Маяк","choices":[{"text":"Оставить тёмным","goto":"bay"},{"text":"Зажечь","goto":"bay","effects":[{"var":"свет","value":true}]}]},{"key":"bay","name":"Гавань","backgrounds":[{"prompt":"Тёмная гавань"},{"prompt":"Гавань под лучом маяка","when":"свет == true"}],"lines":[{"text":"Берег."}],"ending":"Утро"}]}"#
            }else if system==DIRECTOR {r#"{"background":"Маяк","pause":0,"expression":""}"#}else{"План маяка"}.into())
        }
        fn asset(&self, kind: Media, prompt: &str) -> Result<Vec<u8>, String> {
            Ok(
                if kind == Media::Background && prompt.contains("под лучом") {
                    include_bytes!("../../vn-store/tests/media/red.png").to_vec()
                } else {
                    fixture(kind)
                },
            )
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let story = vn_store::project::create(dir, "Маяк").unwrap();
    let brief = Brief {
        source: "Если Вера зажгла маяк, позже показать освещённую гавань.".into(),
        ..Default::default()
    };
    let story = produce(dir, story, &brief, "test", &Lighthouse, &mut |_| {}).unwrap();
    let player = dir.join("player");
    std::fs::write(&player, "fixture").unwrap();
    let native = vn_store::export::export_desktop(dir, &story, &player).unwrap();
    let pack = vn_store::pack::Pack::open(
        std::fs::read(native.join(vn_store::export::PACK_FILE)).unwrap(),
    )
    .unwrap();
    use vn_core::runtime::Runtime;
    for lit in [false, true] {
        let mut rt = Runtime::new(pack.story.clone());
        let id = rt.options()[lit as usize].id.clone();
        assert!(rt.choose(&id));
        let rt = Runtime::restore(pack.story.clone(), rt.save(1)).unwrap().0;
        assert_eq!(rt.state.vars.get("свет"), Some(&Value::Bool(lit)));
        let image = rt.state.stage.background.as_ref().unwrap();
        assert_eq!(
            pack.asset(image).unwrap() == include_bytes!("../../vn-store/tests/media/red.png"),
            lit
        );
    }
    let web = vn_store::export::export_web(dir, &story).unwrap();
    let check = r#"const assert=require('node:assert/strict'),fs=require('fs'),{Runtime}=require('./runtime.js'),story=require('./story.json');
        const pics=[]; for(const lit of [false,true]){let rt=Runtime.start(story);assert(rt.choose(rt.options()[Number(lit)].id));rt=Runtime.restore(story,rt.save(1)).rt;
        assert.equal(rt.state.vars['свет'],lit); pics.push(fs.readFileSync(rt.state.stage.background));} assert(!pics[0].equals(pics[1]));"#;
    assert!(std::process::Command::new("node")
        .args(["-e", check])
        .current_dir(web)
        .status()
        .unwrap()
        .success());
}

#[test]
fn screenplay_traces_manuscript_evidence_to_the_saved_scene() {
    struct Writer;
    impl Cloud for Writer {
        fn asset(&self, _: Media, _: &str) -> Result<Vec<u8>, String> { unreachable!() }
        fn text(&self, _: &str, prompt: &str) -> Result<String, String> {
            let id = prompt.lines().find(|line| line.starts_with("[src-") && line.contains("Лампа"))
                .and_then(|line| line.split_once(']')).expect("выдержка с устойчивой ссылкой").0.trim_start_matches('[');
            Ok(serde_json::json!({"scenes":[{"key":"bay","name":"Гавань","source_ids":[id],"lines":[{"text":"Лампа горит."}],"ending":"Утро"}]}).to_string())
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let base = vn_store::project::create(tmp.path(), "Порт").unwrap();
    let brief = Brief { source: "# Порт\nЛампа горит.\nВ тумане слышен звон.".into(), ..Default::default() };
    let story = screenplay(tmp.path(), base, &brief, "test", &Writer).unwrap();
    vn_store::project::save(tmp.path(), &story).unwrap();
    let loaded = vn_store::project::load(tmp.path()).unwrap();
    let data = serde_json::to_value(&loaded.story.scenes[0]).unwrap();
    assert_eq!(data["source_ids"].as_array().unwrap().len(), 1);
}

#[test]
fn screenplay_refuses_a_citation_outside_its_manuscript() {
    struct Writer;
    impl Cloud for Writer {
        fn asset(&self, _: Media, _: &str) -> Result<Vec<u8>, String> { unreachable!() }
        fn text(&self, _: &str, _: &str) -> Result<String, String> {
            Ok(r#"{"scenes":[{"key":"end","name":"Порт","source_ids":["src-invented"],"ending":"Утро"}]}"#.into())
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let base = vn_store::project::create(tmp.path(), "Порт").unwrap();
    let brief = Brief { source: "Утром героиня покидает порт.".into(), ..Default::default() };
    let error = screenplay(tmp.path(), base.clone(), &brief, "test", &Writer).unwrap_err();
    assert!(error.contains("src-invented"));
    assert_eq!(vn_store::project::load(tmp.path()).unwrap().story, base);
}

#[test]
fn production_accepts_an_unused_scene_if_a_finale_is_playable() {
    let dir = tempfile::tempdir().unwrap();
    let mut story = vn_store::demo::create(dir.path()).unwrap();
    let mut unused = Scene::new("Запасная сцена");
    unused.events.push(Event::new(EventKind::End { title: "Запасной финал".into() }));
    story.scenes.push(unused);
    assert!(verify(dir.path(), &story).unwrap().contains("Запасная сцена"));
}
