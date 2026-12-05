//! Черновик привязан к проекту и исходной сцене до явного применения автором.
use crate::{
    ai,
    ai_panel::AiPanel,
    app::Project,
    config::AppConfig,
    production::{self, Brief, Media},
    widgets,
};
use egui::{Context, Ui};
use serde_json::json;
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use vn_core::{cond::Cond, draft, model::*};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Scene,
    Character,
    Variable,
    Background,
    Portrait,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Scene => "Дополнить сцену с ИИ",
            Self::Character => "Создать персонажа с ИИ",
            Self::Variable => "Создать переменную с ИИ",
            Self::Background => "Создать фон с ИИ",
            Self::Portrait => "Создать портрет с ИИ",
        }
    }
    fn system(self) -> &'static str {
        match self {
        Self::Scene=>draft::LINES_PROMPT,
        Self::Character=>r#"Создай персонажа этой истории. Верни только JSON {"name":"Имя","description":"роль, мотивация и постоянные признаки внешности"}."#,
        Self::Variable=>r#"Предложи переменную для последствий выбора. Верни только JSON {"name":"имя_без_пробелов","description":"что меняет выбор и как использовать значение","initial":false}. initial — логическое, целое или строковое значение."#,
        Self::Background=>r#"Ты художник окружения. Верни JSON {"prompt":"задание художнику: место, время, освещение, стиль, видимые последствия выбора; без людей и надписей","when":"условие показа"}. Для изображения конкретной ветки используй сравнение существующей переменной с её значением, например свет == true. Если фон общий, оставь when пустым. Условие автора приоритетно."#,
        Self::Portrait=>"Напиши задание художнику по выбранной ветке. Сохрани место, время суток, одежду, внешность, освещение и видимые последствия выбора. Для фона опиши окружение без персонажей, для портрета — выбранного героя на прозрачном фоне. Верни только текст задания."
    }
    }
    fn image(self) -> bool {
        matches!(self, Self::Background | Self::Portrait)
    }
}

pub(crate) fn button(ui: &mut Ui, p: &mut Project, kind: Kind) {
    let available = p.scene.is_some() && (kind != Kind::Portrait || p.character.is_some());
    if ui
        .add_enabled(available, egui::Button::new(kind.label()))
        .clicked()
    {
        p.element = Some(Editor::new(p, kind));
    }
}

enum Reply {
    Text(String),
    Image(Vec<u8>),
}
type Answer = Result<Reply, String>;
pub(crate) struct Editor {
    kind: Kind,
    scene: SceneId,
    actor: Option<CharId>,
    anchor: Option<EventId>,
    before: Story,
    brief: Brief,
    wish: String,
    condition: String,
    response: String,
    error: String,
    paths: Vec<(String, String)>,
    path: usize,
    reference: String,
    job: Option<Receiver<Answer>>,
    image: Option<Vec<u8>>,
    preview: Option<egui::TextureHandle>,
}

impl Editor {
    fn new(p: &Project, kind: Kind) -> Self {
        let scene = p.scene.clone().expect("выбрана сцена");
        let reference = p
            .character
            .as_ref()
            .and_then(|id| p.story.character(id))
            .and_then(|c| c.expressions.first())
            .filter(|e| kind == Kind::Portrait && p.files.contains(&e.image))
            .map(|e| e.image.clone())
            .unwrap_or_default();
        Self {
            kind,
            scene,
            actor: p.character.clone(),
            anchor: p.event.clone(),
            before: p.story.clone(),
            brief: p.brief.clone(),
            wish: String::new(),
            condition: String::new(),
            response: String::new(),
            error: String::new(),
            paths: vec![],
            path: 0,
            reference,
            job: None,
            image: None,
            preview: None,
        }
    }

    fn request(&self, p: &Project) -> String {
        let sc = p.story.scene(&self.scene).expect("проверен снимок");
        let history = self
            .paths
            .get(self.path)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| production::route_context(&p.story, sc, &p.brief));
        json!({"задача":self.kind.label(),"пожелание":self.wish,"сцена":sc,"позиция":self.anchor,"предыстория":history,
        "персонажи":p.story.characters,"выбранный_персонаж":self.actor,"референс":self.reference,"условие_показа":self.condition,
        "переменные":p.story.variables,"стиль":p.brief.style,"канон":crate::routes::scene_canon(&p.brief, &sc.id),"факты":p.brief.facts}).to_string()
    }

    fn start(&mut self, work: impl FnOnce() -> Answer + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.error.clear();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }
    fn poll(&mut self, ctx: &Context) {
        let Some(rx) = &self.job else { return };
        let answer = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(_) => Err("Задание прервано.".into()),
        };
        self.job = None;
        match answer {
            Ok(Reply::Text(s)) => {
                self.response = s;
                if self.kind == Kind::Background {
                    #[derive(serde::Deserialize)]
                    struct ArtBrief {
                        prompt: String,
                        #[serde(default)]
                        when: String,
                    }
                    if let Ok(brief) = read_json::<ArtBrief>(&self.response) {
                        self.response = brief.prompt;
                        if self.condition.trim().is_empty() {
                            self.condition = brief.when;
                        }
                    }
                }
                self.image = None;
                self.preview = None;
            }
            Ok(Reply::Image(b)) => match image::load_from_memory(&b) {
                Ok(img) => {
                    let img = img.thumbnail(400, 240).to_rgba8();
                    let size = [img.width() as usize, img.height() as usize];
                    self.preview = Some(ctx.load_texture(
                        "Черновик иллюстрации",
                        egui::ColorImage::from_rgba_unmultiplied(size, &img),
                        Default::default(),
                    ));
                    self.image = Some(b);
                }
                Err(e) => self.error = e.to_string(),
            },
            Err(e) => self.error = e,
        }
    }
    fn insertion_point(&self, sc: &Scene) -> usize {
        if self.kind == Kind::Scene {
            return sc.events.len()
                - usize::from(sc.events.last().is_some_and(|e| {
                    e.kind.is_terminal() || matches!(e.kind, EventKind::Choice { .. })
                }));
        }
        if let Some(i) = self.anchor.as_ref().and_then(|id| sc.event_index(id)) {
            return i + usize::from(!sc.events[i].kind.is_terminal());
        }
        sc.events
            .iter()
            .take_while(|e| matches!(e.kind, EventKind::Background { .. }))
            .count()
    }

    fn route_ui(&mut self, ui: &mut Ui, p: &Project) {
        if ui.button("Выбрать прохождение до сцены").clicked() {
            match crate::routes::explore(&p.story, None) {
                Ok(result) => {
                    // Пауза существует только в копии: движок останавливается также между
                    // мгновенными событиями и даёт значения ровно в точке вставки.
                    let mut snapshot = p.story.clone();
                    let sc = snapshot.scene_mut(&self.scene).expect("проверен снимок");
                    let marker = Event::new(EventKind::Wait { seconds: 0.1 });
                    let marker_id = marker.id.clone();
                    sc.events.insert(self.insertion_point(sc), marker);
                    self.paths = result
                        .paths
                        .iter()
                        .filter_map(|r| {
                            Some((
                                r.label(),
                                crate::routes::history_at_event(
                                    &snapshot,
                                    r,
                                    &self.scene,
                                    Some(&marker_id),
                                    &p.brief,
                                )?,
                            ))
                        })
                        .collect();
                    self.path = 0;
                    if self.paths.is_empty() {
                        self.error="Нет полного прохождения до этой сцены. Доступен контекст связанных сцен.".into();
                    }
                }
                Err(e) => self.error = e,
            }
        }
        if let Some((label, _)) = self.paths.get(self.path) {
            egui::ComboBox::from_id_salt("element-route")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (i, (label, _)) in self.paths.iter().enumerate() {
                        ui.selectable_value(&mut self.path, i, label);
                    }
                });
        }
    }
    fn image_request(
        &mut self,
        p: &Project,
        cfg: &AppConfig,
        media_key: &str,
    ) -> Result<(), String> {
        let portrait = self.kind == Kind::Portrait;
        let kind = if portrait {
            Media::Portrait
        } else {
            Media::Background
        };
        let prompt = self.response.clone();
        let reference = if self.reference.is_empty() {
            None
        } else {
            if !p.files.contains(&self.reference) {
                return Err("Референс отсутствует.".into());
            }
            Some(std::fs::read(p.dir.join(&self.reference)).map_err(|e| e.to_string())?)
        };
        let effective=cfg.ai.for_production(media_key,"");
        if effective.single_model==Some(true){
            self.start(move||crate::single_model::paint(&effective,kind,&prompt,reference.as_deref()).map(Reply::Image));
            return Ok(());
        }
        let (base, key, model) =
            production::image_connection(&cfg.ai, &p.brief.media, media_key, kind)?;
        self.start(move || {
            production::fetch_media(
                base.trim_end_matches('/'),
                &key,
                kind,
                &prompt,
                &model,
                "",
                "",
                reference.as_deref(),
            )
            .map(Reply::Image)
        });
        Ok(())
    }
    fn apply(&self, p: &mut Project) -> Result<(), String> {
        match self.kind {
            Kind::Scene => {
                let d = draft::parse_draft(&self.response)?;
                if draft::append_lines(&mut p.story, &self.scene, &d) == 0 {
                    return Err("В ответе нет реплик.".into());
                }
            }
            Kind::Character => {
                let c: draft::DraftCharacter = read_json(&self.response)?;
                let name = c.name.trim();
                if name.is_empty() || p.story.characters.iter().any(|ch| ch.name == name) {
                    return Err("Введите уникальное имя персонажа.".into());
                }
                let mut ch = Character::new(name);
                ch.description = c.description;
                p.character = Some(ch.id.clone());
                p.story.characters.push(ch);
            }
            Kind::Variable => {
                let mut v: VarDef = read_json(&self.response)?;
                v.name = v.name.trim().into();
                if v.name.is_empty()
                    || !v.name.chars().all(|c| c.is_alphanumeric() || c == '_')
                    || p.story.variables.iter().any(|x| x.name == v.name)
                {
                    return Err(
                        "Введите уникальное имя переменной из букв, цифр и подчёркиваний.".into(),
                    );
                }
                p.story.variables.push(v);
            }
            Kind::Portrait | Kind::Background => self.apply_image(p)?,
        }
        Ok(())
    }
    fn apply_image(&self, p: &mut Project) -> Result<(), String> {
        let data = self
            .image
            .as_ref()
            .ok_or("Сначала создайте изображение по заданию.")?;
        let when = if self.kind == Kind::Background && !self.condition.trim().is_empty() {
            let c = Cond::parse(&self.condition)?;
            if c.vars()
                .iter()
                .any(|name| !p.story.variables.iter().any(|v| v.name == *name))
            {
                return Err("В условии указана неизвестная переменная.".into());
            }
            Some(c)
        } else {
            None
        };
        let folder = if self.kind == Kind::Portrait {
            "characters"
        } else {
            "backgrounds"
        };
        let digest = ring::digest::digest(&ring::digest::SHA256, data);
        let hash: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let path = format!("assets/{folder}/ai-{hash}.png");
        vn_store::fsutil::write_atomic(&p.dir.join(&path), data).map_err(|e| e.to_string())?;
        p.files.insert(path.clone());
        if self.kind == Kind::Portrait {
            let c = p
                .story
                .characters
                .iter_mut()
                .find(|c| Some(&c.id) == self.actor.as_ref())
                .ok_or("Выберите персонажа.")?;
            let name = (1..)
                .map(|i| format!("Портрет {i}"))
                .find(|n| !c.expressions.iter().any(|e| &e.name == n))
                .unwrap();
            c.expressions.push(Expression { name, image: path });
        } else {
            let sc = p.story.scene_mut(&self.scene).ok_or("Сцена удалена.")?;
            let at = self.insertion_point(sc);
            let mut event = Event::new(EventKind::Background {
                image: path,
                fade: 0.0,
            });
            event.background_when = when;
            let id = event.id.clone();
            sc.events.insert(at, event);
            p.select(Some(self.scene.clone()), Some(id));
        }
        Ok(())
    }

    fn select_reference(&mut self, ui: &mut Ui, p: &Project) {
        let previous = self.reference.clone();
        egui::ComboBox::from_label("Референс для художника")
            .selected_text(if self.reference.is_empty() {
                "Без референса"
            } else {
                &self.reference
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.reference, String::new(), "Без референса");
                for file in &p.files {
                    if matches!(
                        Path::new(file).extension().and_then(|x| x.to_str()),
                        Some("png" | "jpg" | "jpeg" | "webp")
                    ) {
                        ui.selectable_value(&mut self.reference, file.clone(), file);
                    }
                }
            });
        if previous != self.reference {
            self.image = None;
            self.preview = None;
        }
    }

    fn review(&mut self, ui: &mut Ui, p: &mut Project, cfg: &AppConfig, media_key: &str) -> bool {
        ui.label(if self.kind.image() {
            "Задание художнику"
        } else {
            "Черновик · можно исправить перед применением"
        });
        let before = self.response.clone();
        widgets::manuscript_field(ui, "element-reply", &mut self.response, 5, "");
        if self.response != before {
            self.image = None;
            self.preview = None;
        }
        if self.kind.image() {
            let kind = if self.kind == Kind::Portrait {
                Media::Portrait
            } else {
                Media::Background
            };
            let model = cfg
                .ai
                .assigned("image")
                .map(|s| s.model)
                .unwrap_or_else(|| p.brief.media.model(kind).into());
            if cfg.ai.for_production(media_key,"").single_model==Some(true){ui.label(format!("Геометрическая иллюстрация · {}",cfg.ai.model));} else {ui.label(format!("Изображение · {model}. Выберите художника в «Подключение и модели → Модели по этапам»."));}
            if ui.button("Создать изображение по заданию").clicked() {
                if let Err(e) = self.image_request(p, cfg, media_key) {
                    self.error = e;
                }
            }
            if let Some(texture) = &self.preview {
                ui.image(texture);
            }
        }
        let ready = self.job.is_none() && (!self.kind.image() || self.image.is_some());
        if ui
            .add_enabled(ready, egui::Button::new("Применить к проекту"))
            .clicked()
        {
            match self.apply(p) {
                Ok(()) => {
                    p.status = "Черновик применён. Отменить — Ctrl+Z.".into();
                    return true;
                }
                Err(e) => self.error = e,
            }
        }
        false
    }

    pub(crate) fn show(
        &mut self,
        ctx: &Context,
        p: &mut Project,
        ai_panel: &mut AiPanel,
        cfg: &mut AppConfig,
        media_key: &str,
        cfg_path: &Path,
    ) -> bool {
        self.poll(ctx);
        let mut open = true;
        let mut applied = false;
        egui::Window::new(self.kind.label())
            .default_width(520.0)
            .vscroll(true)
            .open(&mut open)
            .show(ctx, |ui| {
                if self.before != p.story || self.brief != p.brief {
                    ui.label("Проект изменился. Откройте новый черновик для актуальной сцены.");
                    return;
                }
                let scene = p.story.scene(&self.scene).expect("проверен снимок");
                ui.strong(format!("Сцена · {}", scene.name));
                if self.kind == Kind::Portrait {
                    if let Some(c) = self.actor.as_ref().and_then(|id| p.story.character(id)) {
                        ui.label(format!("Персонаж · {}", c.name));
                    }
                }
                ui.collapsing("Подключение и модели", |ui| {
                    if ai_panel.connections(ui, &mut cfg.ai, &p.brief) {
                        cfg.save(cfg_path);
                    }
                });
                let role = if self.kind.image() { "stage" } else { "script" };
                let settings = cfg.ai.for_production(media_key,"").for_role(role);
                ui.label(format!("Текст · {}", settings.model));
                if self.job.is_some() {
                    ui.spinner();
                    ui.label("Ожидаем ответ модели…");
                    return;
                }
                self.route_ui(ui, p);
                widgets::manuscript_field(
                    ui,
                    "element-wish",
                    &mut self.wish,
                    2,
                    "Что нужно добавить к истории?",
                );
                if self.kind == Kind::Background {
                    ui.label("Условие показа фона");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.condition)
                            .hint_text("Например: доверие >= 2"),
                    );
                }
                if self.kind.image() {
                    self.select_reference(ui, p);
                }
                if ui.button("Подготовить черновик").clicked() {
                    if let Some(err) = settings.missing() {
                        self.error = err.into();
                    } else {
                        let prompt = self.request(p);
                        let system = self.kind.system();
                        let dir = p.dir.clone();
                        let source = p.brief.source.clone();
                        let vision = cfg.ai.for_production(media_key,"").for_role("vision");
                        self.start(move || {
                            let source = crate::references::expand(&dir, &source, &vision)?;
                            ai::ask(
                                &settings,
                                system,
                                &format!("{prompt}\nРукопись автора:\n{source}"),
                            )
                            .map(Reply::Text)
                        });
                    }
                }
                if !self.response.is_empty() {
                    applied = self.review(ui, p, cfg, media_key);
                }
                if !self.error.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
                }
            });
        open && !applied
    }
}

fn read_json<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    let s = text.trim();
    let s = s
        .strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .unwrap_or(s)
        .trim_end_matches("```");
    serde_json::from_str(s.trim()).map_err(|e| format!("Проверьте JSON черновика: {e}"))
}
