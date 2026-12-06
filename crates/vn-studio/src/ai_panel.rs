//! Вкладка «ИИ»: подключение, мини-инструкция, создание и продолжение истории.
use crate::ai::{self, AiSettings, Protocol, PRESETS};
use crate::app::Project;
use crate::ops;
use crate::widgets::row;
use egui::{Color32, RichText, Ui};
use std::sync::mpsc::{channel, Receiver};
use vn_core::draft::{self, Draft};
use vn_core::model::SceneId;

type Reply = Result<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    NewStory,
    Continue,
    Branch,
}

pub struct AiPanel {
    idea_import: crate::manuscript::Importer,
    wish_import: crate::manuscript::Importer,
    pub request_game: bool,
    pub mode: Mode,
    pub wish: String,
    pub scenes: u32,
    pub language: String,
    pub models: Vec<String>,
    /// Черновик, ожидающий решения автора, и то, куда он предназначен.
    pub draft: Option<(Draft, Mode, Option<SceneId>)>,
    pub message: Option<Result<String, String>>,
    job: Option<(Receiver<Reply>, Mode, Option<SceneId>)>,
    models_job: Option<Receiver<Result<Vec<String>, String>>>,
    source_story: Option<(vn_core::model::Story, crate::production::Brief)>,
    histories: Option<(vn_core::model::Story, crate::production::Brief, SceneId, Vec<(String,String)>)>,
    history: Option<usize>,
    branch_label: String,
}

impl Default for AiPanel {
    fn default() -> Self {
        Self { request_game:false, idea_import: Default::default(), wish_import: Default::default(), mode: Mode::NewStory, wish: String::new(), scenes: 6, language: "русский".into(), models: vec![], draft: None, message: None, job: None, models_job: None, source_story: None, histories: None, history: None, branch_label: String::new() }
    }
}

impl AiPanel {
    /// Принять ответ модели: разобрать и показать автору, ничего не меняя в проекте.
    pub fn receive(&mut self, reply: Result<String, String>, mode: Mode, scene: Option<SceneId>) {
        match reply.and_then(|text| draft::parse_draft(&text)) {
            Ok(d) => {
                self.message = None;
                if mode == Mode::Branch {
                    self.branch_label = d.scenes[0].name.clone();
                }
                self.draft = Some((d, mode, scene));
            }
            Err(e) => self.message = Some(Err(e)),
        }
    }

    /// Добавить просмотренный черновик в проект.
    pub fn accept(&mut self, p: &mut Project) {
        let Some((d, mode, scene)) = self.draft.take() else { return };
        if self.source_story.take().is_some_and(|(story,brief)| story != p.story || brief != p.brief) {
            self.message = Some(Err("История изменилась после запроса. Запустите генерацию по актуальной версии.".into()));
            return;
        }
        match (mode, scene) {
            (Mode::Branch, Some(source)) => match draft::attach_branch(&mut p.story, &source, &self.branch_label, &d) {
                Ok(added) => {
                    p.select(added.first().cloned(), None);
                    self.message = Some(Ok(format!("Ветка добавлена. Новых сцен: {}.", added.len())));
                }
                Err(error) => {
                    self.message = Some(Err(error));
                    return;
                }
            },
            (Mode::Continue | Mode::Branch, None) => {
                self.message = Some(Err("Исходная сцена не выбрана.".into()));
                return;
            }
            (Mode::Continue, Some(scene)) => {
                let n = draft::append_lines(&mut p.story, &scene, &d);
                self.message = Some(Ok(format!("В сцену добавлено реплик: {n}. Отменить — Ctrl+Z.")));
                p.select(Some(scene), None);
            }
            _ => {
                if let Err(error) = draft::validate_rules(&d, &p.story) {
                    self.message = Some(Err(error));
                    return;
                }
                let blank = (p.story.scenes.len() == 1 && p.story.scenes[0].events.is_empty()).then(|| p.story.scenes[0].id.clone());
                let new = draft::apply_draft(&mut p.story, &d);
                if let (Some(old), Some(first)) = (blank, new.first()) {
                    p.story.remove_scene(&old, None);
                    p.story.redirects.remove(&old);
                    p.story.meta.start_scene = Some(first.clone());
                }
                ops::auto_layout(&mut p.story, false);
                self.message = Some(Ok(format!("Добавлено сцен: {}. Проверьте историю кнопкой «Проверить»; отменить — Ctrl+Z.", new.len())));
                p.select(new.first().cloned(), None);
            }
        }
        p.tab = crate::app::Tab::Graph;
        p.graph_view = egui::Rect::ZERO;
    }

    fn poll(&mut self, ui: &Ui) {
        if let Some((rx, mode, scene)) = &self.job {
            if let Ok(reply) = rx.try_recv() {
                let (mode, scene) = (*mode, scene.clone());
                self.job = None;
                self.receive(reply, mode, scene);
            }
        }
        if let Some(rx) = &self.models_job {
            if let Ok(reply) = rx.try_recv() {
                self.models_job = None;
                match reply {
                    Ok(m) if m.is_empty() => self.message = Some(Err("Сервер ответил, но моделей нет. Для Ollama скачайте модель командой «ollama pull …».".into())),
                    Ok(m) => {
                        self.message = Some(Ok(format!("Подключение работает. Доступно моделей: {}.", m.len())));
                        self.models = m;
                    }
                    Err(e) => self.message = Some(Err(e)),
                }
            }
        }
        if self.job.is_some() || self.models_job.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    pub(crate) fn connections(&mut self, ui: &mut Ui, settings: &mut AiSettings, brief: &crate::production::Brief) -> bool {
        self.poll(ui);
        let before = settings.clone();
        self.settings_ui(ui, settings, brief);
        before != *settings
    }

    fn settings_ui(&mut self, ui: &mut Ui, s: &mut AiSettings, brief: &crate::production::Brief) {
        self.connection_fields(ui, s);
        self.connection_guide(ui, s, brief, true);
    }

    pub(crate) fn production_connection(&mut self, ui: &mut Ui, s: &mut AiSettings, brief: &crate::production::Brief, single: bool) {
        self.poll(ui);
        self.connection_fields(ui,s);
        if let Some(Err(error)) = &self.message { ui.colored_label(Color32::LIGHT_RED, error); }
        if single {
            let provider = PRESETS[s.preset.min(PRESETS.len()-1)].name;
            let model = if s.model.trim().is_empty() { "выберите модель" } else { s.model.trim() };
            ui.label(format!("Исполнитель всех этапов — {provider} / {model}"));
        }
        let title = if single { "Инструкция подключения" } else { "Инструкция и модели по этапам" };
        ui.collapsing(title, |ui| self.connection_guide(ui, s, brief, !single));
    }

    fn connection_fields(&mut self, ui: &mut Ui, s: &mut AiSettings) {
        ui.strong("Провайдер для текста");
        let before = s.preset;
        let mut preset = s.preset.min(PRESETS.len() - 1);
        egui::ComboBox::from_id_salt("ai-preset").selected_text(PRESETS[preset].name).width(250.0).show_ui(ui, |ui| {
            for (i, p) in PRESETS.iter().enumerate() {
                ui.selectable_value(&mut preset, i, p.name);
            }
        });
        if preset != before {
            s.use_preset(preset);
            self.models.clear();
            self.models_job=None;
        }
        row(ui, "Адрес сервера", |ui| {
            if ui.add(egui::TextEdit::singleline(&mut s.base_url).desired_width(250.0).hint_text("http://…/v1")).changed() {
                s.api_key.clear();
                self.models.clear();
                self.models_job=None;
            }
        });
        if !s.is_local() {
            ui.push_id(preset, |ui| crate::widgets::api_key(ui, "Ключ API", &mut s.api_key));
        }
        row(ui, "Модель", |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.model).desired_width(170.0).hint_text("название модели"));
            if !self.models.is_empty() {
                ui.menu_button("▾ выбрать", |ui| {
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for m in &self.models {
                            if ui.button(m).clicked() {
                                s.model = m.clone();
                                ui.close();
                            }
                        }
                    });
                });
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(self.models_job.is_none(), egui::Button::new("Список моделей / проверить подключение")).clicked() {
                let (tx, rx) = channel();
                let settings = s.clone();
                std::thread::spawn(move || drop(tx.send(ai::list_models(&settings))));
                self.models_job = Some(rx);
            }
            if self.models_job.is_some() {
                ui.spinner();
            }
        });
        if s.protocol == Protocol::Anthropic && s.preset != 4 {
            ui.weak("Протокол: Anthropic");
        }
    }

    fn connection_guide(&mut self, ui: &mut Ui, s: &mut AiSettings, brief: &crate::production::Brief, assignments: bool) {
        let provider = &PRESETS[s.preset.min(PRESETS.len() - 1)];
        let model = s.model.trim();
        let selected = if model.is_empty() { provider.name.to_string() } else { format!("{} / {model}", provider.name) };
        ui.strong(format!("Подключение — {selected}"));
        ui.label(format!("1. {}", provider.setup[0]));
        ui.hyperlink_to("Открыть сервис / документацию", provider.docs);
        ui.label(format!("2. {}", provider.setup[1]));
        if provider.local {
            ui.label("3. Сверьте адрес локального сервера. На этом компьютере ключ не требуется.");
        } else {
            ui.label("3. Проверьте адрес сервера выше и нажмите «Вставить ключ».");
        }
        ui.label("4. Нажмите «Список моделей / проверить подключение». Выберите ID в меню рядом с полем «Модель» или введите его вручную.");
        if !assignments {
            ui.label("5. Проверьте выбранную модель на короткой сцене.");
        } else if !model.is_empty() {
            ui.label(format!("5. В разделе «Модели по этапам» назначьте {model} на нужную задачу. Для пробы сгенерируйте черновик одной сцены."));
        } else {
            ui.label("5. После выбора модели назначьте её на нужный этап и проверьте генерацию одной сцены.");
        }
        if !model.is_empty() {
            use crate::instructions::{PLAN, SCRIPT, STAGE, AUDIT, SEQUEL};
            ui.collapsing(format!("Задания для {model} по этапам"), |ui| {
                for (i, guide) in [PLAN, SCRIPT, STAGE, AUDIT, SEQUEL].into_iter().enumerate() {
                    ui.strong(format!("{}. {}", i + 1, guide.1));
                    ui.label(guide.task(brief));
                }
            });
        }
        if !assignments { return; }
        ui.collapsing("Модели по этапам",|ui|{
            for (id,name) in [("plan","План"),("script","Сценарий и продолжение"),("stage","Постановка"),("audit","Аудит и канон"),("vision","Иллюстрации Word"),("image","Художник · Images API")] {
                let config=s.for_role(id);
                if id == "image" && s.assigned(id).is_none() {
                    ui.label("Художник — настройки графики производства");
                } else {
                    ui.label(format!("{name} — {} / {}",PRESETS[config.preset.min(PRESETS.len()-1)].name,config.model));
                }
                ui.push_id(id,|ui|ui.horizontal(|ui|{
                    if ui.add_enabled(s.missing().is_none() && (id != "image" || s.protocol == Protocol::OpenAi),egui::Button::new("Назначить выбранную")).clicked(){s.assign_role(id);}
                    if ui.button(if id == "image" { "Использовать настройки графики" } else { "Следовать общему выбору" }).clicked(){s.clear_role(id);}
                }));
            }
        });
    }

    fn draft_ui(&mut self, ui: &mut Ui, p: &mut Project) {
        let Some((d, mode, source)) = &self.draft else { return };
        ui.separator();
        ui.strong("Черновик от ИИ — посмотрите перед добавлением");
        if *mode == Mode::Branch {
            if let Some(scene) = source.as_ref().and_then(|id| p.story.scene(id)) {
                ui.label(format!("Новый маршрут из сцены «{}»", scene.name));
            }
            row(ui, "Вариант выбора для игрока", |ui| ui.text_edit_singleline(&mut self.branch_label));
        }
        egui::ScrollArea::vertical().id_salt("draft").max_height(ui.available_height() - 50.0).show(ui, |ui| {
            if !d.characters.is_empty() && *mode == Mode::NewStory {
                ui.label(format!("Персонажи: {}", d.characters.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")));
            }
            for s in &d.scenes {
                egui::CollapsingHeader::new(format!("{} — реплик: {}", s.name, s.lines.len())).id_salt(&s.key).default_open(d.scenes.len() == 1).show(ui, |ui| {
                    for l in &s.lines {
                        ui.label(match &l.speaker {
                            Some(who) => format!("{who}: {}", l.text),
                            None => l.text.clone(),
                        });
                    }
                    for c in &s.choices {
                        ui.label(RichText::new(format!("➤ {}", c.text)).color(crate::app::ACCENT));
                    }
                    if let Some(e) = &s.ending {
                        ui.label(RichText::new(format!("⚑ Концовка: {e}")).color(vn_view::draw::GOLD));
                    }
                });
            }
        });
        let mut accept = false;
        let can_accept = *mode != Mode::Branch || !self.branch_label.trim().is_empty();
        ui.horizontal(|ui| {
            accept = ui.add_enabled(can_accept, egui::Button::new(RichText::new("✔ Добавить в проект").color(Color32::WHITE))).clicked();
            if ui.button("Отклонить").clicked() {
                self.draft = None;
            }
        });
        if accept {
            self.accept(p);
        }
    }

    fn generate_ui(&mut self, ui: &mut Ui, s: &AiSettings, p: &mut Project) {
        ui.strong("Что сделать");
        ui.vertical(|ui| {
            ui.radio_value(&mut self.mode, Mode::NewStory, "Новая история");
            ui.radio_value(&mut self.mode, Mode::Continue, "Дописать диалог");
            ui.radio_value(&mut self.mode, Mode::Branch, "Добавить ветку сюжета");
        });
        match self.mode {
            Mode::NewStory => {
                let before = p.brief.source.clone();
                self.idea_import.source_ui(ui, p);
                if before != p.brief.source {
                    if let Err(error) = vn_store::fsutil::write_json(&p.dir.join(crate::production::BRIEF), &p.brief) {
                        self.message = Some(Err(error.to_string()));
                    }
                }
                let empty_project = p.story.scenes.len() == 1 && p.story.scenes[0].events.is_empty();
                let can_release = empty_project && !p.brief.source.trim().is_empty() && self.job.is_none() && self.draft.is_none();
                if ui.add_enabled(can_release, egui::Button::new("Создать готовую игру")).on_hover_text("План, сценарий, постановка и сборка ZIP для новой истории").clicked() {
                    self.request_game = true;
                }
                row(ui, "Сцен в черновике", |ui| ui.add(egui::Slider::new(&mut self.scenes, 2..=20)));
            }
            Mode::Continue | Mode::Branch => {
                if self.mode == Mode::Branch {
                    ui.weak("Игрок получит дополнительный выбор. Исходный маршрут останется доступен.");
                }
                ui.label(format!("Сцена: {}", p.current_scene().map(|s| s.name.as_str()).unwrap_or("не выбрана")));
                if let Some(scene) = p.current_scene() {
                    if self.histories.as_ref().is_some_and(|(story,brief,id,_)| story != &p.story || brief != &p.brief || id != &scene.id) {
                        self.histories = None;
                        self.history = None;
                    }
                    if ui.button("Найти прохождения до этой сцены").clicked() {
                        match crate::routes::explore(&p.story,None) {
                            Ok(result) => {
                                let histories: Vec<_> = result.paths.iter().filter_map(|r| Some((r.label(),crate::routes::history_at(&p.story,r,&scene.id,&p.brief)?))).collect();
                                self.history = (!histories.is_empty()).then_some(0);
                                self.message = Some(Ok(result.summary(&p.story)));
                                self.histories = Some((p.story.clone(),p.brief.clone(),scene.id.clone(),histories));
                            }
                            Err(e) => self.message = Some(Err(e)),
                        }
                    }
                    if let Some((_,_,_,choices)) = &self.histories {
                        for (i,(label,_)) in choices.iter().enumerate() {
                            ui.radio_value(&mut self.history,Some(i),label);
                        }
                    }
                }
                crate::widgets::manuscript_field(ui,"wish",&mut self.wish,3,"Что должно произойти дальше (необязательно)");
                self.wish_import.ui(ui,&mut self.wish,&p.dir);
            }
        }
        row(ui, "Язык текста", |ui| ui.add(egui::TextEdit::singleline(&mut self.language).desired_width(120.0)));
        let scene = p.current_scene().cloned();
        let problem = s.missing().or(match self.mode {
            Mode::NewStory if p.brief.source.trim().is_empty() => Some("Опишите идею истории."),
            Mode::Branch | Mode::Continue if scene.as_ref().is_some_and(|sc|p.brief.locked.contains(&sc.id)) => Some("Сцена закреплена на вкладке «Производство»."),
            Mode::Branch if !scene.as_ref().is_some_and(draft::can_attach_branch) => Some("Выберите сцену с выбором маршрута, переходом или концовкой."),
            Mode::Continue if scene.is_none() => Some("Выберите сцену в левой панели."),
            _ => None,
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(problem.is_none() && self.job.is_none() && self.draft.is_none(), egui::Button::new(RichText::new(if self.mode == Mode::NewStory { "Создать черновик сценария" } else { "✦ Сгенерировать" }).color(Color32::WHITE))).clicked() {
                let user = match (self.mode, &scene) {
                    (Mode::Branch, Some(sc)) => draft::branch_prompt(&p.story, sc, &self.wish, &self.language),
                    (Mode::Continue, Some(sc)) => draft::continue_prompt(&p.story, sc, &self.wish, &self.language),
                    _ => draft::story_prompt(&p.brief.source, self.scenes, &self.language),
                };
                let context = scene.as_ref().filter(|_| self.mode != Mode::NewStory).map(|sc| self.history.and_then(|i|self.histories.as_ref()?.3.get(i)).map(|(_,text)|text.clone()).unwrap_or_else(||crate::production::route_context(&p.story,sc,&p.brief))).unwrap_or_else(|| p.brief.facts.clone());
                let guide=match self.mode {Mode::NewStory=>crate::instructions::SCRIPT,Mode::Branch=>crate::instructions::BRANCH,Mode::Continue=>crate::instructions::DIALOG};
                let user=guide.prompt(&p.brief,&format!("{user}\n{context}"));
                let (tx, rx) = channel();
                let settings = s.clone();
                let system = if self.mode == Mode::Continue { draft::LINES_PROMPT } else { draft::SYSTEM_PROMPT };
                self.source_story = Some((p.story.clone(),p.brief.clone()));
                let dir=p.dir.clone();
                let vision=settings.for_role("vision");
                std::thread::spawn(move || drop(tx.send(crate::references::expand(&dir,&user,&vision).and_then(|u|ai::ask(&settings,system,&u)))));
                self.job = Some((rx, self.mode, scene.map(|s| s.id)));
                self.message = None;
            }
            if self.job.is_some() {
                ui.spinner();
                ui.label("ИИ пишет… Локальной модели может понадобиться несколько минут.");
                if ui.button("Отменить").clicked() {
                    self.job = None;
                }
            } else if let Some(why) = problem {
                ui.weak(why);
            }
        });
        match &self.message {
            Some(Ok(m)) => drop(ui.colored_label(Color32::LIGHT_GREEN, m)),
            Some(Err(e)) => drop(ui.colored_label(Color32::LIGHT_RED, e)),
            None => {}
        }
        self.draft_ui(ui, p);
    }

    /// Возвращает `true`, если настройки подключения изменились и их нужно сохранить.
    pub fn ui(&mut self, ui: &mut Ui, s: &mut AiSettings, p: &mut Project) -> bool {
        self.poll(ui);
        let before = s.clone();
        ui.columns(2, |cols| {
            egui::ScrollArea::vertical().id_salt("ai-left").show(&mut cols[0], |ui| self.settings_ui(ui, s, &p.brief));
            egui::ScrollArea::vertical().id_salt("ai-right").show(&mut cols[1], |ui| self.generate_ui(ui, &s.for_role("script"), p));
        });
        *s != before
    }
}
