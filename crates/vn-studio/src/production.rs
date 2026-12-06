//! Рукопись, план, постановка и возобновляемые задания облачного производства.
use crate::ai::{self, AiSettings};
use crate::instructions as guide;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, io::Write, path::Path, time::Duration};
use vn_core::{
    draft,
    model::*,
};

pub const BRIEF: &str = "production/brief.json";
const PLAN: &str = "Составь редактируемый поэпизодный план визуальной новеллы. Укажи персонажей, цель каждой сцены, входящие маршруты, факты на каждом маршруте, выборы и финалы. Сохрани закреплённые автором факты и цитаты дословно.";
pub const DIRECTOR: &str = r#"Ты режиссёр визуальной новеллы. Для данной сцены верни только JSON {"background":"описание места без людей и надписей","pause":0.4,"expression":"выражение лица из списка имеющихся"}. Добавь поле mood (night или calm) для музыки сцены и поле dialog (top, center или bottom) для положения панели реплик. Подбери читаемый text_color (массив RGB от 0 до 255) и text_scale (0.8–1.4) по требованиям к интерфейсу. Выбери фон и паузу в секундах по смыслу."#;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brief {
    pub instructions: std::collections::BTreeMap<String, String>,
    pub route_facts: std::collections::BTreeMap<String, String>,
    pub media: MediaConfig,
    pub audit: String,
    pub canon: Vec<String>,
    /// Индекс досье первой части для сцен конкретного продолжения.
    pub canon_scenes: std::collections::BTreeMap<SceneId, usize>,
    pub source: String,
    pub facts: String,
    pub plan: String,
    pub style: String,
    pub locked: BTreeSet<SceneId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaConfig {
    pub background: String,
    pub portrait: String,
    pub speech: String,
    pub variants: bool,
    pub default_voice: String,
    pub voice_speed: f32,
    pub voices: std::collections::BTreeMap<String, String>,
}
impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            variants: false,
            default_voice: "alloy".into(),
            voice_speed: 1.0,
            background: "gpt-image-2.6-flare".into(),
            portrait: "gpt-image-2.6-sunburst".into(),
            speech: "gpt-4o-mini-tts".into(),
            voices: Default::default(),
        }
    }
}
impl MediaConfig {
    pub fn model(&self, kind: Media) -> &str {
        match kind {
            Media::Background => &self.background,
            Media::Portrait => &self.portrait,
            Media::Voice => &self.speech,
            Media::Ambience => "elevenlabs/sound-generation/8s",
        }
    }
    fn voice(&self, name: &str) -> &str {
        self.voices
            .get(name)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(self.default_voice.as_str())
    }
}

pub fn load_brief(dir: &Path) -> Result<Brief, String> {
    match fs::read(dir.join(BRIEF)) {
        Ok(bytes) => { let mut brief = serde_json::from_slice(&bytes).map_err(err)?; crate::routes::migrate_facts(&mut brief); Ok(brief) },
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
    fn expand_references(&self, _dir: &Path, source: &str) -> Result<String, String> {
        Ok(source.to_owned())
    }
    fn system_voice(&self) -> bool {false}
    fn speech_enabled(&self) -> bool {true}
    fn image_cache_model(&self) -> Option<String> { None }
    fn portrait_edit(&self, _prompt: &str, _reference: &[u8]) -> Result<Vec<u8>, String> {
        Err("Этот провайдер не поддерживает редактирование портретов".into())
    }
    fn speech(&self, text: &str, _voice: &str, _instructions: &str) -> Result<Vec<u8>, String> {
        self.asset(Media::Voice, text)
    }
    fn ambience_enabled(&self) -> bool {
        false
    }
    fn text(&self, system: &str, prompt: &str) -> Result<String, String>;
    fn asset(&self, kind: Media, prompt: &str) -> Result<Vec<u8>, String>;
}

pub struct Providers {
    pub text_ai: AiSettings,
    pub media: MediaConfig,
    pub media_key: String,
    pub ambience_key: String,
    pub paused: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) fn image_connection(ai: &AiSettings, media: &MediaConfig, key: &str, kind: Media) -> Result<(String,String,String),String> {
    if let Some(image) = ai.assigned("image") {
        if let Some(msg) = image.missing() { return Err(msg.into()); }
        if image.protocol != ai::Protocol::OpenAi { return Err("Выберите подключение с Images API.".into()); }
        return Ok((image.base_url,image.api_key,image.model));
    }
    let base = "https://api.openai.com/v1";
    let key = if key.trim().is_empty() && ai.base_url.trim_end_matches('/') == base { &ai.api_key } else { key };
    if key.trim().is_empty() {return Err("Назначьте модель с Images API в разделе «Модели по этапам» или введите ключ графики на вкладке «Производство».".into());}
    Ok((base.into(),key.into(),media.model(kind).into()))
}

impl Providers {
    fn single_model(&self) -> bool { self.text_ai.single_model == Some(true) }

    fn check_active(&self) -> Result<(), String> {
        if self.paused.load(std::sync::atomic::Ordering::Acquire) {
            Err("Производство приостановлено. Готовые материалы сохранены.".into())
        } else {
            Ok(())
        }
    }
}

impl Cloud for Providers {
    fn expand_references(&self, dir: &Path, source: &str) -> Result<String, String> {
        crate::references::expand(dir, source, &self.text_ai.for_role("vision"))
    }
    fn system_voice(&self) -> bool {self.single_model()}
    fn speech_enabled(&self) -> bool {!self.system_voice() || crate::single_model::speech_available()}
    fn image_cache_model(&self) -> Option<String> {
        if self.single_model(){return Some(format!("geometry-v1/{}/{}", self.text_ai.base_url,self.text_ai.model));}
        self.text_ai.assigned("image").map(|s| format!("{}/{}",s.base_url,s.model))
    }
    fn portrait_edit(&self, prompt: &str, reference: &[u8]) -> Result<Vec<u8>, String> {
        self.check_active()?;
        if self.single_model(){return crate::single_model::paint(&self.text_ai,Media::Portrait,prompt,Some(reference));}
        let (base,key,model) = image_connection(&self.text_ai,&self.media,&self.media_key,Media::Portrait)?;
        fetch_media(base.trim_end_matches('/'), &key, Media::Portrait, prompt, &model, "", "", Some(reference))
    }
    fn ambience_enabled(&self) -> bool {
        !self.single_model() && !self.ambience_key.trim().is_empty()
    }
    fn text(&self, system: &str, prompt: &str) -> Result<String, String> {
        self.check_active()?;
        let role = if system == PLAN {
            "plan"
        } else if system == DIRECTOR {
            "stage"
        } else if system == draft::SYSTEM_PROMPT {
            "script"
        } else {
            "audit"
        };
        ai::ask(&self.text_ai.for_role(role), system, prompt)
    }
    fn speech(&self, text: &str, voice: &str, instructions: &str) -> Result<Vec<u8>, String> {
        self.check_active()?;
        if self.single_model(){return crate::single_model::speech(text);}
        if self.media.speech.starts_with("eleven_") {
            if self.ambience_key.trim().is_empty()
                || !voice.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                || voice == "alloy"
            {
                return Err("Для ElevenLabs укажите ключ и voice_id героя.".into());
            }
            let mut res = ureq::post(format!("https://api.elevenlabs.io/v1/text-to-speech/{voice}"))
                .header("xi-api-key", self.ambience_key.trim())
                .header("Accept", "audio/mpeg")
                .send_json(json!({"text":text,"model_id":self.media.speech,"voice_settings":{"speed":self.media.voice_speed}}))
                .map_err(|e| media_request_error(e, "Озвучка · ElevenLabs", "ключ ElevenLabs"))?;
            let bytes = res
                .body_mut()
                .with_config()
                .limit(32 * 1024 * 1024)
                .read_to_vec()
                .map_err(err)?;
            return if bytes.is_empty() {
                Err("Пустая запись речи".into())
            } else {
                Ok(bytes)
            };
        }
        fetch_media(
            "https://api.openai.com/v1",
            &self.media_key,
            Media::Voice,
            text,
            &self.media.speech,
            voice,
            instructions,
            None,
        )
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
                .map_err(|e| media_request_error(e, "Звуковое окружение · ElevenLabs", "ключ ElevenLabs"))?;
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
        if matches!(kind, Media::Portrait | Media::Background) {
            if self.single_model(){return crate::single_model::paint(&self.text_ai,kind,prompt,None);}
            let (base,key,model) = image_connection(&self.text_ai,&self.media,&self.media_key,kind)?;
            return fetch_media(base.trim_end_matches('/'), &key, kind, prompt, &model, "", "", None);
        }
        fetch_media("https://api.openai.com/v1", &self.media_key, kind, prompt, self.media.model(kind), "alloy", "", None)
    }
}

fn media_request_error(error: ureq::Error, task: &str, key_field: &str) -> String {
    match error {
        ureq::Error::StatusCode(401) => format!("{task}: HTTP 401. Сервис отклонил ключ API. В «Производстве» проверьте {key_field} и повторите постановку."),
        other => format!("{task}: {other}"),
    }
}

pub(crate) fn fetch_media(
    base: &str,
    key: &str,
    kind: Media,
    prompt: &str,
    model: &str,
    voice: &str,
    instructions: &str,
    reference: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let (mut endpoint, mut body) = match kind {
        Media::Voice => (
            "audio/speech",
            json!({"model":model,"voice":voice,"input":prompt,"response_format":"mp3"}),
        ),
        media => (
            "images/generations",
            json!({"model":model,"prompt":prompt,"quality":"medium","n":1,
                "size":if media == Media::Portrait {"1024x1536"} else {"1536x1024"},
                "background":if media == Media::Portrait {"transparent"} else {"opaque"},"output_format":"png"}),
        ),
    };
    if !model.starts_with("gpt-image-") && matches!(kind,Media::Background|Media::Portrait) {
        body = json!({"model":model,"prompt":prompt,"n":1,"response_format":"b64_json"});
    }
    if let Some(bytes) = reference {
        let mime = if bytes.starts_with(b"\x89PNG") {
            "image/png"
        } else if bytes.starts_with(&[255, 216, 255]) {
            "image/jpeg"
        } else if bytes.get(8..12) == Some(b"WEBP") {
            "image/webp"
        } else {
            return Err("Эталон должен быть PNG, JPEG или WebP".into());
        };
        endpoint = "images/edits";
        body["images"] = json!([{"image_url":format!("data:{mime};base64,{}",STANDARD.encode(bytes))}]);
    }
    if kind == Media::Voice && model.starts_with("gpt-") && !instructions.is_empty() {
        body["instructions"] = json!(instructions);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let mut response = agent
        .post(format!("{base}/{endpoint}"))
        .header("Authorization", ai::bearer_header(key))
        .send_json(body)
        .map_err(|error| {
            let operation = match kind {
                Media::Voice => "озвучка",
                Media::Portrait => "портрет",
                Media::Background => "фон",
                Media::Ambience => "звуки",
            };
            let provider = ai::PRESETS.iter().find(|p| p.base_url == base).map_or("Совместимый сервис", |p| p.name);
            let field = if kind == Media::Voice { "ключ OpenAI для графики и речи" }
                else { "ключ назначенного художника или ключ OpenAI для графики и речи" };
            media_request_error(error, &format!("{operation} · {provider} / {model}"), field)
        })?;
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

pub(crate) fn hash(parts: &[&str]) -> String {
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
        Ok(bytes) if !rel.starts_with("assets/") || vn_store::media::validate(rel, &bytes).is_ok() => return Ok(bytes),
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(err(e)),
    }
    let bytes = make()?;
    if rel.starts_with("assets/") { vn_store::media::validate(rel, &bytes)?; }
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

/// Строка-разделитель оставляет автору контроль над границами запросов.
fn chapters(source: &str) -> Result<Vec<String>, String> {
    let mut parts = vec![String::new()];
    for line in source.lines() {
        if line.trim() == "===" {
            parts.push(String::new());
        } else {
            let current = parts.last_mut().unwrap();
            current.push_str(line);
            current.push('\n');
        }
    }
    if parts.len() > 1 && parts.iter().any(|p| p.trim().is_empty()) {
        return Err("Пустая глава рядом с разделителем ===.".into());
    }
    Ok(parts)
}

pub fn plan(dir: &Path, brief: &Brief, model: &str, cloud: &impl Cloud) -> Result<String, String> {
    let mut plans = Vec::new();
    let mut units=Vec::new();
    for part in chapters(&brief.source)? {
        let mut unit=String::new();
        for line in part.lines() {
            if line.starts_with("# ") && !unit.trim().is_empty(){units.push(std::mem::take(&mut unit));}
            unit.push_str(line);unit.push('\n');
        }
        if !unit.trim().is_empty(){units.push(unit);}
    }
    for (i, part) in units.iter().enumerate() {
        let expanded = cloud.expand_references(dir, part)?;
        let previous = plans.last().map(String::as_str).unwrap_or("");
        let checklist=PLAN_AREAS.iter().map(|(name,hint)|format!("{name}: {hint}")).collect::<Vec<_>>().join("\n");
        let prompt = format!("Для каждого пункта и подраздела материала укажи, в какой сцене и каким игровым действием или ресурсом он реализуется. Сохрани исходные заголовки. Свяжи характеристики персонажей, локации, правила мира и выборы с проверяемым результатом. Заверши план отдельными заполненными строками:\n{checklist}\nРаздел {}. Материал автора:\n{expanded}\nПлан предыдущего раздела:\n{previous}\nЗакреплённые факты и реплики:\n{}", i+1, brief.facts);
        let result = text(dir, model, cloud, PLAN, &guide::PLAN.prompt(brief, &prompt), |s| {
            if s.trim().is_empty() { Err("План пуст".into()) } else { Ok(s.to_owned()) }
        })?;
        let title=part.lines().next().unwrap_or("").trim();
        plans.push(if title.starts_with("# ") {format!("{title}\n{result}")}else{result});
    }
    Ok(plans.join("\n\n"))
}

/// Разделы с героями и правилами мира служат общим материалом, игровые главы пишутся отдельно.
fn screenplay_parts(source:&str)->Result<Vec<String>,String>{
    let explicit=chapters(source)?;
    if explicit.len()>1 {return Ok(explicit);}
    let mut parts=Vec::<String>::new();
    let mut shared=String::new();
    let mut chapter_level=None;
    for line in source.lines(){
        let line_start=line.trim_start();
        let heading=line_start.trim_start_matches('#');
        let level=line_start.len()-heading.len();
        if (1..=6).contains(&level) && heading.starts_with(' '){
            let title=heading.trim().to_lowercase();
            if title.starts_with("глава ") || title.starts_with("chapter "){
                chapter_level=Some(level);parts.push(String::new());
            } else if chapter_level.is_some_and(|l|level<=l){chapter_level=None;}
        }
        let out=if chapter_level.is_some(){parts.last_mut().unwrap()}else{&mut shared};
        out.push_str(line);out.push('\n');
    }
    if parts.is_empty(){return Ok(explicit);}
    for p in &mut parts{p.push_str("\nОбщие требования рукописи:\n");p.push_str(&shared);}
    Ok(parts)
}

pub fn screenplay(dir: &Path, mut story: Story, brief: &Brief, model: &str, cloud: &impl Cloud) -> Result<Story, String> {
    if story.scenes.len() != 1 || !story.scenes[0].events.is_empty() || brief.locked.contains(&story.scenes[0].id) {
        return Ok(story);
    }
    let manuscript = crate::coverage::Manuscript::read(&brief.source);
    let parts = screenplay_parts(&manuscript.annotated)?;
    let mut links = Vec::<SceneId>::new();
    let mut carry = String::new();
    for (index, part) in parts.iter().enumerate() {
        let allowed = manuscript.ids_in(part);
        let expanded = cloud.expand_references(dir, part)?;
        let continues = index + 1 < parts.len();
        let bridge = if continues { "Хотя бы один выход в следующую главу обозначь ending со значением NEXT_CHAPTER. Другие именованные финалы завершают игру." } else { "Заверши маршруты именованными финалами." };
        let prompt = format!("Создай игровые сцены раздела {} из {}. Все сцены достижимы. Используй язык рукописи. {bridge} Для каждой сцены перечисли в массиве source_ids метки src-… тех пунктов и иллюстраций, которые использованы в этой сцене. Копируй метки из этого раздела без квадратных скобок. Пропущенные пункты оставь без ссылки.\n{expanded}\nПлан:\n{}\nЗакреплённые факты и цитаты:\n{}\nСцены перехода из предыдущей главы (альтернативные входы):\n{carry}", index+1,parts.len(),brief.plan,brief.facts);
        let prompt = format!("{prompt}\nПеременные проекта: {}", serde_json::to_string(&story.variables).map_err(err)?);
        let mut d = text(dir,model,cloud,draft::SYSTEM_PROMPT,&guide::SCRIPT.prompt(brief,&prompt),|reply| {
            let d = draft::parse_draft(reply)?;
            draft::validate_rules(&d, &story)?;
            for scene in &d.scenes {
                if let Some(id) = scene.source_ids.iter().find(|id| !allowed.contains(id.as_str())) {
                    return Err(format!("Сцена «{}» ссылается на отсутствующий пункт рукописи {id}.", scene.name));
                }
            }
            if d.scenes.iter().any(|s| s.ending.as_deref()==Some("NEXT_CHAPTER")) != continues {
                return Err("Проверьте переход NEXT_CHAPTER между главами.".into());
            }
            let mut check = Story::new("Проверка");
            check.variables = story.variables.clone();
            draft::apply_draft(&mut check,&d);
            verify_draft(dir,&check)?;
            Ok(d)
        })?;
        if parts.len() > 1 {
            for scene in &mut d.scenes { scene.chapter = Some(format!("Глава {}",index+1)); }
        }
        let added = draft::apply_draft(&mut story,&d);
        for id in links.drain(..) {
            let exit = story.scene_mut(&id).unwrap().events.last_mut().unwrap();
            exit.kind = EventKind::Goto { scene: added[0].clone() };
        }
        carry.clear();
        for (sc,id) in d.scenes.iter().zip(added) {
            if sc.ending.as_deref()==Some("NEXT_CHAPTER") {
                links.push(id);
                carry.push_str(&format!("{}: {}\n",sc.name,sc.lines.iter().map(|l|l.text.as_str()).collect::<Vec<_>>().join(" / ")));
            }
        }
    }
    Ok(story)
}

fn resource_path(cloud:&impl Cloud, kind: Media, prompt: &str, media: &MediaConfig, voice: &str, instructions: &str) -> String {
    let (folder, ext) = match kind {
        Media::Portrait => ("characters", "png"),
        Media::Background => ("backgrounds", "png"),
        Media::Voice if cloud.system_voice() => ("sounds", "wav"),
        _ => ("sounds", "mp3"),
    };
    let model = match kind {
        Media::Voice if media.speech.starts_with("eleven_") => format!("{}/{voice}/{}", media.speech, media.voice_speed),
        Media::Voice => format!("{}/{voice}", media.speech),
        _ => media.model(kind).to_owned(),
    };
    format!("assets/{folder}/ai-{}.{ext}", hash(&[&model, prompt, instructions]))
}
fn resource(
    dir: &Path,
    kind: Media,
    prompt: &str,
    cloud: &impl Cloud,
    media: &MediaConfig,
    voice: &str,
    instructions: &str,
) -> Result<String, String> {
    let cache_model = if matches!(kind, Media::Background | Media::Portrait) {
        cloud.image_cache_model()
    } else { None };
    let rel = resource_path(cloud,kind, prompt, media, voice, cache_model.as_deref().unwrap_or(instructions));
    cache(dir, &rel, || {
        if kind == Media::Voice {
            cloud.speech(prompt, voice, instructions)
        } else {
            cloud.asset(kind, prompt)
        }
    })?;
    Ok(rel)
}

#[derive(Deserialize)]
struct Direction {
    #[serde(default)] text_color: Option<[u8;3]>,
    #[serde(default)] text_scale: Option<f32>,
    #[serde(default)] mood: String,
    #[serde(default)] dialog: Option<DialogPos>,
    background: String,
    pause: f32,
    expression: String,
}

fn direct(
    dir: &Path,
    model: &str,
    cloud: &impl Cloud,
    sc: &Scene,
    story: &Story,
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
    let cast: Vec<_> = story.characters
        .iter()
        .map(|c| (&c.name, &c.description, &c.expressions))
        .collect();
    let request = json!({"context":route_context(story,sc,brief),"scene_description":sc.description,"variables":story.variables,"new_expressions":if brief.media.variants{"Можно предложить новое выражение, подходящее к эмоциональному перелому."}else{"Выбери существующее выражение."},"scene":sc.name,"lines":lines,"cast":cast,"style":brief.style,"facts":brief.facts,"production_plan":brief.plan}).to_string();
    text(dir, model, cloud, DIRECTOR, &guide::STAGE.prompt(brief, &request), |s| {
        let shot: Direction =
            serde_json::from_str(s.trim().trim_start_matches("```json").trim_end_matches("```").trim()).map_err(err)?;
        if shot.background.trim().is_empty() || !(0.0..=10.0).contains(&shot.pause) {
            return Err("Некорректная постановка сцены".into());
        }
        Ok(shot)
    })
}

fn background_event(dir: &Path, brief: &Brief, cloud: &impl Cloud, description: &str) -> Result<Event, String> {
    let prompt = guide::BG.prompt(brief, &format!("{}. {}", brief.style, description));
    let image = resource(dir, Media::Background, &prompt, cloud, &brief.media, "", "")?;
    Ok(Event::new(EventKind::Background { image, fade: 0.3 }))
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
    let screenplay = story.clone();
    for sc in &mut story.scenes {
        if brief.locked.contains(&sc.id) {
            continue;
        }
        progress(format!("Постановка — {}", sc.name));
        let mut events = Vec::new();
        let shot = if sc.events.iter().any(|e| matches!(e.kind, EventKind::Background { .. })) {
            None
        } else {
            let shot = direct(dir, model, cloud, sc, &screenplay, &brief)?;
            let description = sc.backgrounds.first().filter(|cue| cue.when.is_none())
                .map_or(shot.background.as_str(), |cue| cue.prompt.as_str());
            events.push(background_event(dir, &brief, cloud, description)?);
            Some(shot)
        };
        let mut variants = Vec::new();
        for cue in sc.backgrounds.drain(..) {
            if let Some(condition) = cue.when {
                let mut event = background_event(dir, &brief, cloud, &cue.prompt)?;
                event.background_when = Some(condition);
                variants.push(event);
            }
        }
        let after_base = sc.events.iter().position(|event| matches!(event.kind, EventKind::Background { .. }))
            .map_or(0, |index| index + 1);
        sc.events.splice(after_base..after_base, variants);
        if !sc.events.iter().any(|e|matches!(e.kind,EventKind::DialogBox{..})) {
            events.push(Event::new(EventKind::DialogBox{pos:shot.as_ref().and_then(|s|s.dialog).unwrap_or_default()}));
        }
        if !sc.events.iter().any(|e| matches!(e.kind,EventKind::PlayMusic{..}|EventKind::StopMusic{..})) {
            let night=shot.as_ref().is_some_and(|s|s.mood=="night");
            let file = if night {"assets/music/studio-night.wav"} else {"assets/music/studio-calm.wav"};
            cache(dir,file,||Ok(vn_store::soundtrack::wav(if night { &[220.,261.63,196.,246.94] } else { &[261.63,329.63,392.,329.63] },1.2,0.24)))?;
            events.push(Event::new(EventKind::PlayMusic{track:file.into(),volume:0.25,fade:1.0,looped:true}));
        }
        if !sc.events.iter().any(|e|matches!(e.kind,EventKind::Sound{..})) {
            if !cloud.ambience_enabled() {
                let file="assets/sounds/studio-transition.wav";
                cache(dir,file,||Ok(vn_store::soundtrack::wav(&[440.,659.25],0.14,0.24)))?;
                events.push(Event::new(EventKind::Sound{file:file.into(),volume:0.25}));
            } else {
            progress(format!("Атмосфера — {}", sc.name));
            let setting = shot.as_ref().map_or(sc.description.as_str(), |s| s.background.as_str());
            let sound = resource(
                dir,
                Media::Ambience,
                &guide::AMBIENCE.prompt(&brief, &format!("{}. {}", sc.name, setting)),
                cloud,
                &brief.media,
                "",
                "",
            )?;
            events.push(Event::new(EventKind::Sound {
                file: sound,
                volume: 0.35,
            }));
        }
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
            if let EventKind::Say{look,..}=&mut event.kind {
                if let Some(direction)=&shot {
                    if look.color.is_none(){look.color=direction.text_color;}
                    if look.size.is_none(){look.size=direction.text_scale.filter(|s|(0.8..=1.4).contains(s));}
                }
            }
            if let EventKind::Say{speaker:None,text,sound,..}=&mut event.kind {
                let instructions=guide::SPEECH.task(&brief);
                let voice=brief.media.voice("Рассказчик");
                let target=resource_path(cloud,Media::Voice,text,&brief.media,voice,&instructions);
                if cloud.speech_enabled() && (sound.is_none() || sound.as_ref().is_some_and(|p|p.starts_with("assets/sounds/ai-") && (*p!=target || !dir.join(p).is_file()))) {
                    *sound=Some(resource(dir,Media::Voice,text,cloud,&brief.media,voice,&instructions)?);
                }
            }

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
                        &guide::PORTRAIT.prompt(&brief, &format!("{}. {}. {}", brief.style, ch.name, ch.description)),
                        cloud,
                        &brief.media,
                        "",
                        "",
                    )?;
                    ch.expressions.push(Expression {
                        name: "Основной".into(),
                        image: portrait,
                    });
                }
                if brief.media.variants {
                    if let Some(emotion) = shot
                        .as_ref()
                        .map(|s| s.expression.trim())
                        .filter(|s| !s.is_empty() && !ch.expressions.iter().any(|e| e.name == *s))
                    {
                        let root = dir.join("assets").canonicalize().map_err(err)?;
                        let source = dir.join(&ch.expressions[0].image).canonicalize().map_err(err)?;
                        if !source.starts_with(root) {
                            return Err("Эталон должен находиться в ресурсах проекта".into());
                        }
                        let reference = fs::read(source).map_err(err)?;
                        let prompt =
                            guide::PORTRAIT.prompt(&brief, &format!("{}: выражение лица — {emotion}. {}", ch.name, brief.style));
                        let key = hash(&[
                            cloud.image_cache_model().as_deref().unwrap_or(&brief.media.portrait),
                            &prompt,
                            &STANDARD.encode(digest(&SHA256, &reference).as_ref()),
                        ]);
                        let image = format!("assets/characters/ai-{key}.png");
                        cache(dir, &image, || cloud.portrait_edit(&prompt, &reference))?;
                        ch.expressions.push(Expression {
                            name: emotion.to_owned(),
                            image,
                        });
                    }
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
                    p.starts_with("assets/sounds/ai-")
                        && (*p
                            != resource_path(cloud,
                                Media::Voice,
                                text,
                                &brief.media,
                                brief.media.voice(&ch.name),
                                &guide::SPEECH.task(&brief),
                            )
                            || !dir.join(p).is_file())
                });
                if cloud.speech_enabled() && (sound.is_none() || outdated) {
                    progress(format!("Озвучка — {}", ch.name));
                    *sound = Some(resource(
                        dir,
                        Media::Voice,
                        text,
                        cloud,
                        &brief.media,
                        brief.media.voice(&ch.name),
                        &guide::SPEECH.task(&brief),
                    )?);
                }
            }
            events.push(event);
        }
        sc.events = events;
    }
    for ch in &mut story.characters {
        if ch.expressions.is_empty() && story.scenes.iter().any(|s| !brief.locked.contains(&s.id)) {
            let prompt=guide::PORTRAIT.prompt(&brief,&format!("{}. {}. {}",brief.style,ch.name,ch.description));
            let image=resource(dir,Media::Portrait,&prompt,cloud,&brief.media,"","")?;
            ch.expressions.push(Expression{name:"Основной".into(),image});
        }
    }
    verify(dir, &story)?;
    Ok(story)
}

pub fn verify(dir: &Path, story: &Story) -> Result<String, String> {
    verify_stage(dir, story, true)
}

pub(crate) fn verify_draft(dir: &Path, story: &Story) -> Result<String, String> {
    let start = story.meta.start_scene.as_ref().ok_or("Нет начальной сцены")?;
    if vn_core::analysis::reachable(story, start).len() != story.scenes.len() {
        return Err("В черновике есть недостижимые сцены.".into());
    }
    verify_stage(dir, story, false)
}

fn verify_stage(dir: &Path, story: &Story, require_art: bool) -> Result<String, String> {
    let report = crate::release_report::Report::inspect_stage(dir, story, &Brief::default(), require_art);
    if report.errors.is_empty() { Ok(report.text) } else { Err(report.errors.join("\n")) }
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
    for rel in ["project.json", "story", "assets", BRIEF,crate::references::FOLDER] {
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
    if let Some(canon) = crate::routes::scene_canon(brief, &scene.id) {
        context.push_str(canon);
        context.push('\n');
    }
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
    #[test]
    fn rejected_image_key_identifies_the_failed_stage() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut length = 0;
            for line in reader.by_ref().lines() {
                let line = line.unwrap().to_ascii_lowercase();
                if line.is_empty() { break; }
                if let Some(size) = line.strip_prefix("content-length:") {
                    length = size.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let error = fetch_media(&base, "sample-secret", Media::Background, "Beach", "artist", "", "", None).unwrap_err();
        server.join().unwrap();
        assert!(error.contains("401") && error.contains("фон") && error.contains("ключ") && error.contains("artist"), "{error}");
        assert!(!error.contains("sample-secret"));
    }

    #[test]
    fn word_chapters_share_character_notes_without_leaking_other_chapters() {
        let source="# Герои\nАня, врач\n# Сюжет\n## Глава 1. Утро\nПисьмо\n## Глава 2. Ночь\nРазгадка\n# Правила\nДва выбора";
        let parts=screenplay_parts(source).unwrap();
        assert_eq!(parts.len(),2);
        assert!(parts[0].contains("Письмо") && !parts[0].contains("Разгадка"));
        assert!(parts.iter().all(|p|p.contains("Аня, врач") && p.contains("Два выбора")));
        let b=Brief{source:source.into(),plan:"Персонажи: Аня\nФоны: дом".into(),..Default::default()};
        let hints=plan_hints(&b).join("\n");
        assert!(hints.contains("Музыка") && hints.contains("Глава 2") && !hints.contains("План · Фоны"));
    }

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
                (
                    "/images/edits",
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
                        assert_eq!(body["model"], MediaConfig::default().portrait);
                        if path.ends_with("edits") {
                            assert!(body["images"][0]["image_url"]
                                .as_str()
                                .unwrap()
                                .starts_with("data:image/png;base64,"));
                        }
                    } else {
                        assert_eq!(body["input"], "Hello");
                        assert_eq!(body["instructions"], "Тихо");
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
        assert!(
            fetch_media(&base, "test", Media::Portrait, "Hero", "gpt-image-2.6-sunburst", "", "", None)
                .unwrap()
                .starts_with(b"\x89PNG")
        );
        fetch_media(
            &base,
            "test",
            Media::Portrait,
            "Исходный портрет, измените эмоцию",
            &MediaConfig::default().portrait,
            "",
            "",
            Some(b"\x89PNG\r\n\x1a\n"),
        )
        .unwrap();
        assert_eq!(
            fetch_media(&base, "test", Media::Voice, "Hello", "gpt-4o-mini-tts", "alloy", "Тихо", None).unwrap(),
            b"ID3 sample"
        );
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("game.zip");
        fs::write(&archive, b"PK archive").unwrap();
        assert!(publish_to(&base, &archive, "selected", "test")
            .unwrap()
            .contains("https://example.test"));
        handler.join().unwrap();
    }
}

pub const PLAN_AREAS: &[(&str,&str)] = &[
    ("Персонажи","опишите внешность, эмоции и спрайты"),
    ("Фоны","укажите места и время действия"),
    ("Музыка","укажите настроение и смену музыкальных тем"),
    ("Звуки","опишите окружение и эффекты"),
    ("Озвучка","назначьте голоса участникам диалогов"),
    ("Интерфейс","опишите панель реплик и выборы игрока"),
];

fn plan_detail(line: &str) -> bool {
    let Some((_,detail))=line.split_once(':') else {return false};
    let value=detail.trim_matches(|c:char|c.is_whitespace() || matches!(c,'*'|'.'|'…'|'-'|'—'|'?'|'!'));
    !value.is_empty() && !matches!(value,"todo"|"tbd"|"позже"|"не готово"|"дописать"|"уточнить"|"заглушка")
}

pub fn plan_hints(brief:&Brief)->Vec<String>{
    let plan=brief.plan.to_lowercase();
    let mut hints:Vec<String>=PLAN_AREAS.iter().filter(|(label,_)|!plan.lines().any(|l|{
        let l=l.trim().trim_start_matches(['#','-','*',' ']);
        l.strip_prefix(&label.to_lowercase()).is_some_and(|s|s.trim_start().starts_with(':') && plan_detail(l))
    })).map(|(label,hint)|format!("План · {label}: {hint}.")).collect();
    for heading in brief.source.lines().filter(|l|l.starts_with('#') && l.trim_start_matches('#').starts_with(' ')).map(|s|s.trim_start_matches('#').trim()){
        if !plan.contains(&heading.to_lowercase()) {hints.push(format!("Раздел Word «{heading}» ещё не отмечен в плане."));}
    }
    hints
}

pub fn readiness(story: &Story, files: &BTreeSet<String>) -> Vec<String> {
    let mut lines=scene_resources(story,files);
    let report=crate::frames::inspect(story,files);
    lines.extend(report.frames.iter().map(|f|f.label(story)));
    lines.extend(report.notes);
    lines
}

pub(crate) fn scene_resources(story:&Story, files:&BTreeSet<String>)->Vec<String>{
    let mut lines = Vec::new();
    for sc in &story.scenes {
        let mut voice = sc.events.iter().filter(|e|matches!(&e.kind,EventKind::Say{speaker:None,sound,..} if !sound.as_ref().is_some_and(|p|files.contains(p)))).count();
        let mut portraits = BTreeSet::new();
        for ev in &sc.events {
            if let EventKind::Say {
                speaker: Some(id),
                sound,
                ..
            } = &ev.kind
            {
                if !sound.as_ref().is_some_and(|p| files.contains(p)) {
                    voice += 1;
                }
                if let Some(c) = story.character(id) {
                    if !c.expressions.iter().any(|e| files.contains(&e.image)) {
                        portraits.insert(c.name.as_str());
                    }
                }
            }
        }
        let mut missing = Vec::new();
        if !sc.backgrounds.is_empty() {
            missing.push(format!("задания на фоны: {}", sc.backgrounds.len()));
        }
        if sc.events.is_empty() {
            missing.push("сценарий".into());
        }
        if !sc.events.iter().any(|e|matches!(&e.kind,EventKind::PlayMusic{track,..} if files.contains(track))) {missing.push("музыка".into());}
        if !sc.events.iter().any(|e|matches!(&e.kind,EventKind::Sound{file,..} if files.contains(file))) {missing.push("эффекты".into());}
        if !sc.events.iter().any(|e|matches!(&e.kind,EventKind::DialogBox{..})) {missing.push("панель реплик по умолчанию".into());}

        if !portraits.is_empty() {
            missing.push(format!("портреты: {}", portraits.into_iter().collect::<Vec<_>>().join(", ")));
        }
        if voice > 0 {
            missing.push(format!("озвучка: {voice}"));
        }
        lines.push(format!(
            "{} — {}",
            sc.name,
            if missing.is_empty() {
                "сценарий, звук и портреты проверены".into()
            } else {
                missing.join(", ")
            }
        ));
    }
    lines
}

impl Providers {
    pub(crate) fn for_project(ai: &AiSettings, media: &MediaConfig, media_key: &str, ambience_key: &str) -> Self {
        let media_key = if ai.single_model == Some(false) && media_key.trim().is_empty()
            && ai.base_url.trim_end_matches('/') == "https://api.openai.com/v1" {
            &ai.api_key
        } else { media_key };
        Self {
            text_ai: ai.clone(),
            media: media.clone(),
            media_key: media_key.into(),
            ambience_key: ambience_key.into(),
            paused: Default::default(),
        }
    }

    pub fn check_models(&self, media: &MediaConfig, roles: &[&str], check_media: bool) -> Result<(), String> {
        {
            let mut checked = BTreeSet::new();
            for &role in roles {
                let s = self.text_ai.for_role(role);
                if let Some(msg) = s.missing() {
                    return Err(format!("{role}: {msg}"));
                }
                if !self.single_model() && s.preset != 5 && checked.insert((s.base_url.clone(), s.model.clone())) {
                    let names = ai::list_models(&s)?;
                    if !names
                        .iter()
                        .any(|m| m == &s.model || m.strip_prefix("models/") == Some(&s.model))
                    {
                        return Err(format!("{role}: модель {} отсутствует в каталоге {}", s.model, s.base_url));
                    }
                }
            }
        }
        if check_media && !self.single_model() {
            let mut ids = BTreeSet::new();
            if self.text_ai.assigned("image").is_some() {
                image_connection(&self.text_ai,media,&self.media_key,Media::Background)?;
            } else {
                ids.extend([media.background.as_str(), media.portrait.as_str()]);
            }
            if !media.speech.starts_with("eleven_") {
                ids.insert(media.speech.as_str());
            }
            if !ids.is_empty() && self.media_key.trim().is_empty() {
                return Err("Введите ключ OpenAI для проверки медиа.".into());
            }
            for id in ids {
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
                    return Err(format!("Некорректный ID модели: {id}"));
                }
                ureq::get(format!("https://api.openai.com/v1/models/{id}"))
                    .header("Authorization", ai::bearer_header(&self.media_key))
                    .call()
                    .map_err(|e| media_request_error(e, &format!("Проверка модели · OpenAI / {id}"), "ключ OpenAI для графики и речи"))?;
            }
            if media.speech.starts_with("eleven_") || self.ambience_enabled() {
                let mut r = ureq::get("https://api.elevenlabs.io/v1/models")
                    .header("xi-api-key", self.ambience_key.trim())
                    .call()
                    .map_err(|e| media_request_error(e, "Каталог моделей · ElevenLabs", "ключ ElevenLabs"))?;
                let models: Vec<Value> = r.body_mut().read_json().map_err(err)?;
                if media.speech.starts_with("eleven_") && !models.iter().any(|m| m["model_id"] == media.speech) {
                    return Err("Речевая модель отсутствует в каталоге ElevenLabs".into());
                }
            }
        }
        Ok(())
    }
}
