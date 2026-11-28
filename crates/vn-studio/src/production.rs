//! Рукопись, план, постановка и возобновляемые задания облачного производства.
use crate::ai::{self, AiSettings};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, io::Write, path::Path, time::Duration};
use vn_core::{
    draft,
    model::*,
    runtime::{Pending, Runtime},
    validate::{validate, Severity},
};
use vn_store::project;

pub const BRIEF: &str = "production/brief.json";
const PLAN: &str = "Составь редактируемый поэпизодный план визуальной новеллы. Укажи персонажей, цель каждой сцены, входящие маршруты, факты на каждом маршруте, выборы и финалы. Сохрани закреплённые автором факты и цитаты дословно.";
pub const DIRECTOR: &str = r#"Ты режиссёр визуальной новеллы. Для данной сцены верни только JSON {"background":"описание места без людей и надписей","pause":0.4,"expression":"выражение лица из списка имеющихся"}. Выбери фон и паузу в секундах по смыслу."#;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brief {
    pub source: String,
    pub facts: String,
    pub plan: String,
    pub style: String,
    pub locked: BTreeSet<SceneId>,
}

pub fn load_brief(dir: &Path) -> Result<Brief, String> {
    match fs::read(dir.join(BRIEF)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(err),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Brief::default()),
        Err(e) => Err(err(e)),
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Media {
    Background,
    Portrait,
    Voice,
    Ambience,
}

pub trait Cloud {
    fn ambience_enabled(&self) -> bool {
        false
    }
    fn text(&self, system: &str, prompt: &str) -> Result<String, String>;
    fn asset(&self, kind: Media, prompt: &str) -> Result<Vec<u8>, String>;
}

pub struct Providers {
    pub text_ai: AiSettings,
    pub media_key: String,
    pub ambience_key: String,
    pub paused: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Providers {
    fn check_active(&self) -> Result<(), String> {
        if self.paused.load(std::sync::atomic::Ordering::Acquire) {
            Err("Производство приостановлено. Готовые материалы сохранены.".into())
        } else {
            Ok(())
        }
    }
}

impl Cloud for Providers {
    fn ambience_enabled(&self) -> bool {
        !self.ambience_key.trim().is_empty()
    }
    fn text(&self, system: &str, prompt: &str) -> Result<String, String> {
        self.check_active()?;
        ai::ask(&self.text_ai, system, prompt)
    }
    fn asset(&self, kind: Media, prompt: &str) -> Result<Vec<u8>, String> {
        self.check_active()?;
        if kind == Media::Ambience {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(180)))
                .build()
                .into();
            let mut response = agent
                .post("https://api.elevenlabs.io/v1/sound-generation")
                .header("xi-api-key", self.ambience_key.trim())
                .header("Accept", "audio/mpeg")
                .send_json(json!({"text":prompt,"duration_seconds":8.0}))
                .map_err(err)?;
            let bytes = response
                .body_mut()
                .with_config()
                .limit(16 * 1024 * 1024)
                .read_to_vec()
                .map_err(err)?;
            if bytes.is_empty() {
                return Err("Пустой ответ сервиса звуковых эффектов".into());
            }
            return Ok(bytes);
        }
        if self.media_key.trim().is_empty() {
            return Err("Укажите ключ OpenAI для создания недостающего изображения или озвучки.".into());
        }
        fetch_media("https://api.openai.com/v1", &self.media_key, kind, prompt)
    }
}

fn fetch_media(base: &str, key: &str, kind: Media, prompt: &str) -> Result<Vec<u8>, String> {
    let (endpoint, body) = match kind {
        Media::Voice => (
            "audio/speech",
            json!({"model":"gpt-4o-mini-tts","voice":"alloy","input":prompt,"response_format":"mp3"}),
        ),
        media => (
            "images/generations",
            json!({"model":"gpt-image-1","prompt":prompt,"quality":"medium","n":1,
                "size":if media == Media::Portrait {"1024x1536"} else {"1536x1024"},
                "background":if media == Media::Portrait {"transparent"} else {"opaque"},"output_format":"png"}),
        ),
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let mut response = agent
        .post(format!("{base}/{endpoint}"))
        .header("Authorization", format!("Bearer {}", key.trim()))
        .send_json(body)
        .map_err(err)?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(err)?;
    if kind == Media::Voice {
        if bytes.is_empty() {
            return Err("Пустая запись речи".into());
        }
        return Ok(bytes);
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(err)?;
    let image = STANDARD
        .decode(
            data["data"][0]["b64_json"]
                .as_str()
                .ok_or("Нет изображения в ответе провайдера")?,
        )
        .map_err(err)?;
    if !image.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Провайдер вернул повреждённое изображение".into());
    }
    Ok(image)
}

fn hash(parts: &[&str]) -> String {
    let encoded = serde_json::to_vec(parts).expect("strings serialize");
    digest(&SHA256, &encoded)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn cache(dir: &Path, rel: &str, make: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    let path = dir.join(rel);
    match fs::read(&path) {
        Ok(bytes) => return Ok(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(err(e)),
    }
    let bytes = make()?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).map_err(err)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    tmp.write_all(&bytes).map_err(err)?;
    tmp.persist(&path).map_err(err)?;
    Ok(bytes)
}

fn text<T>(
    dir: &Path,
    model: &str,
    cloud: &impl Cloud,
    system: &str,
    user: &str,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Result<T, String> {
    let key = hash(&[model, system, user]);
    let bytes = cache(dir, &format!("production/cache/{key}.txt"), || {
        let text = cloud.text(system, user)?;
        parse(&text)?;
        Ok(text.into_bytes())
    })?;
    parse(std::str::from_utf8(&bytes).map_err(err)?)
}

pub fn plan(dir: &Path, brief: &Brief, model: &str, cloud: &impl Cloud) -> Result<String, String> {
    let prompt = format!(
        "Материал автора:\n{}\nЗакреплённые факты и реплики:\n{}",
        brief.source, brief.facts
    );
    text(dir, model, cloud, PLAN, &prompt, |s| {
        if s.trim().is_empty() {
            Err("План пуст".into())
        } else {
            Ok(s.to_owned())
        }
    })
}

pub fn screenplay(dir: &Path, mut story: Story, brief: &Brief, model: &str, cloud: &impl Cloud) -> Result<Story, String> {
    if story.scenes.len() != 1 || !story.scenes[0].events.is_empty() || brief.locked.contains(&story.scenes[0].id) {
        return Ok(story);
    }
    let prompt=format!("Создай связную короткую игру по материалу автора. Все сцены достижимы. Используй язык рукописи.\n{}\nПлан:\n{}\nОбязательные факты и цитаты:\n{}",brief.source,brief.plan,brief.facts);
    let draft = text(dir, model, cloud, draft::SYSTEM_PROMPT, &prompt, |s| {
        let d = draft::parse_draft(s)?;
        draft::validate_exits(&d)?;
        let mut check = Story::new("Проверка");
        draft::apply_draft(&mut check, &d);
        verify(dir, &check)?;
        Ok(d)
    })?;
    draft::apply_draft(&mut story, &draft);
    Ok(story)
}

fn resource_path(kind: Media, prompt: &str) -> String {
    let (folder, ext, model) = match kind {
        Media::Ambience => ("sounds", "mp3", "elevenlabs/sound-generation/8s"),
        Media::Background => ("backgrounds", "png", "gpt-image-1/background"),
        Media::Portrait => ("characters", "png", "gpt-image-1/portrait"),
        Media::Voice => ("sounds", "mp3", "gpt-4o-mini-tts/alloy"),
    };
    format!("assets/{folder}/ai-{}.{ext}", hash(&[model, prompt]))
}
fn resource(dir: &Path, kind: Media, prompt: &str, cloud: &impl Cloud) -> Result<String, String> {
    let rel = resource_path(kind, prompt);
    cache(dir, &rel, || cloud.asset(kind, prompt))?;
    Ok(rel)
}

#[derive(Deserialize)]
struct Direction {
    background: String,
    pause: f32,
    expression: String,
}

fn direct(
    dir: &Path,
    model: &str,
    cloud: &impl Cloud,
    sc: &Scene,
    characters: &[Character],
    brief: &Brief,
) -> Result<Direction, String> {
    let lines: Vec<_> = sc
        .events
        .iter()
        .filter_map(|e| {
            if let EventKind::Say { text, .. } = &e.kind {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    let cast: Vec<_> = characters
        .iter()
        .map(|c| (&c.name, c.expressions.iter().map(|e| &e.name).collect::<Vec<_>>()))
        .collect();
    let request = json!({"scene":sc.name,"lines":lines,"cast":cast,"style":brief.style,"facts":brief.facts}).to_string();
    text(dir, model, cloud, DIRECTOR, &request, |s| {
        let shot: Direction =
            serde_json::from_str(s.trim().trim_start_matches("```json").trim_end_matches("```").trim()).map_err(err)?;
        if shot.background.trim().is_empty() || !(0.0..=10.0).contains(&shot.pause) {
            return Err("Некорректная постановка сцены".into());
        }
        Ok(shot)
    })
}

pub fn produce(
    dir: &Path,
    base: Story,
    brief: &Brief,
    model: &str,
    cloud: &impl Cloud,
    progress: &mut impl FnMut(String),
) -> Result<Story, String> {
    let mut brief = brief.clone();
    if brief.plan.is_empty() && base.scenes.iter().all(|s| s.events.is_empty()) {
        progress("План истории".into());
        brief.plan = plan(dir, &brief, model, cloud)?;
    }
    let mut story = screenplay(dir, base, &brief, model, cloud)?;
    for sc in &mut story.scenes {
        if brief.locked.contains(&sc.id) {
            continue;
        }
        progress(format!("Постановка — {}", sc.name));
        let mut events = Vec::new();
        let shot = if sc.events.iter().any(|e| matches!(e.kind, EventKind::Background { .. })) {
            None
        } else {
            let shot = direct(dir, model, cloud, sc, &story.characters, &brief)?;
            let bg = resource(
                dir,
                Media::Background,
                &format!("Фон визуальной новеллы. {}. {}", brief.style, shot.background),
                cloud,
            )?;
            events.push(Event::new(EventKind::Background { image: bg, fade: 0.3 }));
            Some(shot)
        };
        if cloud.ambience_enabled()
            && !sc
                .events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Sound { .. } | EventKind::PlayMusic { .. }))
        {
            progress(format!("Атмосфера — {}", sc.name));
            let setting = shot.as_ref().map_or(sc.description.as_str(), |s| s.background.as_str());
            let sound = resource(
                dir,
                Media::Ambience,
                &format!("Атмосфера места, без речи. {}. {}", sc.name, setting),
                cloud,
            )?;
            events.push(Event::new(EventKind::Sound {
                file: sound,
                volume: 0.35,
            }));
        }
        // Ручная постановка показа/скрытия героя определяет его присутствие целиком.
        let mut shown: BTreeSet<_> = sc
            .events
            .iter()
            .filter_map(|e| match &e.kind {
                EventKind::ShowCharacter { character, .. } | EventKind::HideCharacter { character, .. } => {
                    Some(character.clone())
                }
                _ => None,
            })
            .collect();
        for mut event in sc.events.drain(..) {
            if let EventKind::Say {
                speaker: Some(id),
                text,
                sound,
                expression,
                ..
            } = &mut event.kind
            {
                let ch = story
                    .characters
                    .iter_mut()
                    .find(|c| c.id == *id)
                    .ok_or("У реплики отсутствует персонаж")?;
                if ch.expressions.is_empty() {
                    progress(format!("Портрет — {}", ch.name));
                    let portrait = resource(
                        dir,
                        Media::Portrait,
                        &format!(
                            "Отдельный персонаж на прозрачном фоне, в полный рост. {}. {}. {}",
                            brief.style, ch.name, ch.description
                        ),
                        cloud,
                    )?;
                    ch.expressions.push(Expression {
                        name: "Основной".into(),
                        image: portrait,
                    });
                }
                if shown.insert(id.clone()) {
                    let expr = expression
                        .clone()
                        .or_else(|| {
                            ch.expressions
                                .iter()
                                .find(|e| shot.as_ref().is_some_and(|s| s.expression == e.name))
                                .map(|e| e.name.clone())
                        })
                        .unwrap_or_else(|| ch.expressions[0].name.clone());
                    let x = if shown.len() % 2 == 1 { 0.32 } else { 0.68 };
                    events.push(Event::new(EventKind::ShowCharacter {
                        character: id.clone(),
                        expression: expr,
                        pos: Pos { x, y: 1.0, scale: 1.0 },
                        fade: 0.25,
                    }));
                }
                if event.delay == 0.0 {
                    event.delay = shot.as_ref().map_or(0.0, |s| s.pause);
                }
                let outdated = sound.as_ref().is_some_and(|p| {
                    p.starts_with("assets/sounds/ai-") && (*p != resource_path(Media::Voice, text) || !dir.join(p).is_file())
                });
                if sound.is_none() || outdated {
                    progress(format!("Озвучка — {}", ch.name));
                    *sound = Some(resource(dir, Media::Voice, text, cloud)?);
                }
            }
            events.push(event);
        }
        sc.events = events;
    }
    verify(dir, &story)?;
    Ok(story)
}

pub fn verify(dir: &Path, story: &Story) -> Result<(), String> {
    let issues = validate(story, &project::list_assets(dir));
    let errors: Vec<_> = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .map(|i| i.message.as_str())
        .collect();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let start = story.meta.start_scene.as_ref().ok_or("Нет начальной сцены")?;
    if vn_core::analysis::reachable(story, start).len() != story.scenes.len() {
        return Err("Есть недостижимые сцены. Проверьте граф.".into());
    }
    // Ограниченный прогон первого маршрута дополняет структурную проверку всего графа.
    let mut rt = Runtime::new(story.clone());
    for _ in 0..10000 {
        match rt.pending() {
            Pending::Ended(_) => return Ok(()),
            Pending::Error(e) => return Err(e.clone()),
            Pending::Choice => {
                let id = rt.options().first().ok_or("Пустой выбор при прохождении")?.id.clone();
                rt.choose(&id);
            }
            _ => rt.advance(),
        }
    }
    Err("Первый маршрут не достиг концовки за 10 000 шагов. Проверьте циклы.".into())
}

/// Передаём автору исходники, включая неиспользованные материалы и рукопись.
pub fn archive_project(dir: &Path, dest: &Path) -> Result<(), String> {
    fn append(zip: &mut zip::ZipWriter<&mut fs::File>, root: &Path, rel: &Path) -> Result<(), String> {
        let path = root.join(rel);
        let meta = fs::symlink_metadata(&path).map_err(err)?;
        if meta.is_symlink() {
            return Err(format!("Замените ссылку обычным файлом: {}", rel.display()));
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(err)? {
                append(zip, root, &rel.join(entry.map_err(err)?.file_name()))?
            }
        } else if meta.is_file() {
            zip.start_file(
                rel.to_string_lossy().replace('\\', "/"),
                zip::write::SimpleFileOptions::default(),
            )
            .map_err(err)?;
            std::io::copy(&mut fs::File::open(path).map_err(err)?, zip).map_err(err)?;
        }
        Ok(())
    }
    let parent = dest.parent().ok_or("Выберите путь архива")?;
    let target_dir = parent.canonicalize().map_err(err)?;
    for folder in ["story", "assets", "production"] {
        if target_dir.starts_with(dir.canonicalize().map_err(err)?.join(folder)) {
            return Err("Сохраните архив вне папки с исходными материалами".into());
        }
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    let mut zip = zip::ZipWriter::new(tmp.as_file_mut());
    for rel in ["project.json", "story", "assets", BRIEF] {
        if dir.join(rel).exists() {
            append(&mut zip, dir, Path::new(rel))?
        }
    }
    zip.finish().map_err(err)?;
    tmp.persist(dest).map_err(err)?;
    Ok(())
}

pub fn publish_netlify(archive: &Path, site: &str, token: &str) -> Result<String, String> {
    publish_to("https://api.netlify.com/api/v1", archive, site, token)
}

fn publish_to(base: &str, archive: &Path, site: &str, token: &str) -> Result<String, String> {
    let site = site.trim();
    if site.is_empty() || !site.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("Укажите ID сайта Netlify".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let auth = format!("Bearer {}", token.trim());
    let mut resp = agent
        .post(format!("{base}/sites/{site}/deploys"))
        .header("Authorization", &auth)
        .header("Content-Type", "application/zip")
        .send(fs::File::open(archive).map_err(err)?)
        .map_err(err)?;
    let mut deploy: Value = resp.body_mut().read_json().map_err(err)?;
    let id = deploy["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .ok_or("Netlify не вернул ID публикации")?
        .to_owned();
    for _ in 0..60 {
        match deploy["state"].as_str() {
            Some("ready") => {
                return Ok(format!(
                    "Игра опубликована: {}",
                    deploy["ssl_url"].as_str().or(deploy["url"].as_str()).unwrap_or(site)
                ))
            }
            Some("error") => return Err(format!("Ошибка публикации: {}", deploy["error_message"])),
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
        deploy = agent
            .get(format!("{base}/deploys/{id}"))
            .header("Authorization", &auth)
            .call()
            .map_err(err)?
            .body_mut()
            .read_json()
            .map_err(err)?;
    }
    Ok(format!(
        "Архив принят Netlify. Проверьте состояние публикации {id} в кабинете сайта."
    ))
}

/// Группируем факты по сценам и входящим переходам: расходящиеся версии событий остаются различимыми.
pub fn route_context(story: &Story, scene: &Scene, brief: &Brief) -> String {
    let edges = story.edges();
    let mut ancestors = BTreeSet::from([scene.id.clone()]);
    let mut queue = vec![scene.id.clone()];
    while let Some(id) = queue.pop() {
        for edge in edges.iter().filter(|e| e.to == id) {
            if ancestors.insert(edge.from.clone()) {
                queue.push(edge.from.clone());
            }
        }
    }
    let mut context=format!("План автора:\n{}\nЗакреплённые факты и дословные цитаты:\n{}\nПредшествующие сцены. Учитывай факты только на том пути, где они произошли.\n",brief.plan,brief.facts);
    for sc in story.scenes.iter().filter(|s| ancestors.contains(&s.id)) {
        context.push_str(&format!("\n{} [{}]. {}\n", sc.name, sc.id, sc.description));
        for event in &sc.events {
            match &event.kind {
                EventKind::Say { speaker, text, .. } => {
                    let name = speaker
                        .as_ref()
                        .and_then(|id| story.character(id))
                        .map_or("Автор", |c| &c.name);
                    context.push_str(&format!("{name}: {text}\n"));
                }
                EventKind::Choice { .. } | EventKind::Branch { .. } | EventKind::Goto { .. } | EventKind::SetVar(_) => context
                    .push_str(&format!(
                        "{}\n",
                        serde_json::to_string(&event.kind).expect("story event serializes")
                    )),
                _ => (),
            }
        }
    }
    context
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read},
        net::TcpListener,
        thread,
    };
    /// Ответы внешних сервисов на локальном HTTP-сервере, включая бинарную речь и ZIP.
    #[test]
    fn sends_media_requests_and_publishes_the_selected_archive() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let handler = thread::spawn(move || {
            for (path, reply) in [
                (
                    "/images/generations",
                    json!({"data":[{"b64_json":STANDARD.encode(b"\x89PNG\r\n\x1a\n")}]})
                        .to_string()
                        .into_bytes(),
                ),
                ("/audio/speech", b"ID3 sample".to_vec()),
                (
                    "/sites/selected/deploys",
                    br#"{"id":"id","state":"ready","ssl_url":"https://example.test"}"#.to_vec(),
                ),
            ] {
                let (mut stream, _) = server.accept().unwrap();
                let mut r = BufReader::new(&stream);
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                assert_eq!(line.split_whitespace().nth(1), Some(path));
                let mut length = None;
                let mut authorized = false;
                loop {
                    line.clear();
                    r.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(value) = lower.strip_prefix("content-length:") {
                        length = Some(value.trim().parse::<usize>().unwrap());
                    }
                    if lower.trim() == "authorization: bearer test" {
                        authorized = true;
                    }
                }
                assert!(authorized);
                let mut data = vec![0; length.unwrap()];
                r.read_exact(&mut data).unwrap();
                if path.contains("deploys") {
                    assert_eq!(&data, b"PK archive");
                } else {
                    let body: Value = serde_json::from_slice(&data).unwrap();
                    if path.contains("images") {
                        assert_eq!(body["background"], "transparent");
                    } else {
                        assert_eq!(body["input"], "Hello");
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.len()
                )
                .unwrap();
                stream.write_all(&reply).unwrap();
            }
        });
        assert!(fetch_media(&base, "test", Media::Portrait, "Hero")
            .unwrap()
            .starts_with(b"\x89PNG"));
        assert_eq!(fetch_media(&base, "test", Media::Voice, "Hello").unwrap(), b"ID3 sample");
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("game.zip");
        fs::write(&archive, b"PK archive").unwrap();
        assert!(publish_to(&base, &archive, "selected", "test")
            .unwrap()
            .contains("https://example.test"));
        handler.join().unwrap();
    }
}
