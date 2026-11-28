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
