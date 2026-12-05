use crate::{
    ai::AiSettings,
    app::Project,
    production::{self, Providers},
};
use egui::{TextEdit, Ui};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use vn_core::{model::Story, runtime::Runtime, save::parse_save};
use vn_store::fsutil::write_json;

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Plan,
    Script,
    Stage,
    Release,
}
enum Reply {
    Progress(String),
    Done(Result<(String, Story), String>),
}

struct Job {
    receiver: Receiver<Reply>,
    before: Story,
    brief: production::Brief,
    step: Step,
}

struct FrameCheck {
    story: Story,
    files: std::collections::BTreeSet<String>,
    result: Receiver<crate::frames::Report>,
    report: Option<crate::frames::Report>,
}

#[derive(Default)]
pub struct ProductionPanel {
    coverage: crate::coverage::Report,
    frames: Option<FrameCheck>,
    importer: crate::manuscript::Importer,
    field_imports:std::collections::BTreeMap<String,crate::manuscript::Importer>,
    pub routes: crate::routes_ui::RoutePanel,
    job: Option<Job>,
    deploy: Option<Receiver<Result<String, String>>>,
    pub(crate) media_key: String,
    ambience_key: String,
    paused: std::sync::Arc<std::sync::atomic::AtomicBool>,
    site: String,
    token: String,
    status: String,
    pending: Option<(Job, String, Story)>,
}

impl Drop for ProductionPanel {
    fn drop(&mut self) {
        self.paused.store(true, std::sync::atomic::Ordering::Release);
    }
}
impl ProductionPanel {
    fn frame_check(&mut self, ui:&mut Ui, p:&mut Project) {
        if self.frames.as_ref().is_some_and(|c| c.story!=p.story || c.files!=p.files) {self.frames=None;}
        if ui.button("Проверить фон на сюжетных ветках").clicked() {
            let (tx,rx)=mpsc::channel();
            let story=p.story.clone();
            let files=p.files.clone();
            self.frames=Some(FrameCheck{story:story.clone(),files:files.clone(),result:rx,report:None});
            std::thread::spawn(move||{let _=tx.send(crate::frames::inspect(&story,&files));});
        }
        let Some(check)=&mut self.frames else{return;};
        if check.report.is_none(){
            match check.result.try_recv(){
                Ok(report)=>check.report=Some(report),
                Err(mpsc::TryRecvError::Empty)=>{ui.spinner();ui.ctx().request_repaint_after(Duration::from_millis(80));return;}
                Err(_)=>{ui.label("Проверка прервана. Запустите её повторно.");return;}
            }
        }
        let report=check.report.as_ref().unwrap();
        if report.frames.is_empty(){ui.label("На проверенных кадрах пропусков фона нет.");}
        for note in &report.notes {ui.label(note);}
        for (i,frame) in report.frames.iter().enumerate(){
            ui.push_id(i,|ui|{
                ui.label(frame.label(&p.story));
                if ui.button("Показать проблемный кадр").clicked(){
                    if let Some(rt)=frame.replay(&p.story){
                        p.select(Some(frame.scene.clone()),frame.event.clone());
                        p.open_preview(rt);
                        if let Some(game)=&mut p.game{game.paused=true;}
                    }
                }
            });
        }
    }

    pub fn from_idea(&mut self,p:&mut Project,settings:&AiSettings,source:&str) {
        p.tab=crate::app::Tab::Production;
        if self.job.is_some() || self.pending.is_some() {
            self.status="Завершите текущее задание производства.".into();return;
        }
        let mut brief=p.brief.clone();
        if brief.source != source {brief.plan.clear();brief.source=source.to_owned();}
        if let Err(e)=write_json(&p.dir.join(production::BRIEF),&brief){self.status=e.to_string();return;}
        p.brief=brief;
        if settings.for_production(&self.media_key,&self.ambience_key).single_model==Some(false)
            && self.media_key.trim().is_empty() && settings.base_url.trim_end_matches('/')=="https://api.openai.com/v1" {
            self.media_key=settings.api_key.clone();
        }
        self.start(Step::Release,p,settings);
    }

    fn start(&mut self, step: Step, p: &Project, settings: &AiSettings) {
        let settings=settings.for_production(&self.media_key,&self.ambience_key);
        let dir = p.dir.clone();
        let story = p.story.clone();
        let mut brief = p.brief.clone();
        self.paused = Default::default();
        let providers = Providers {
            ambience_key: self.ambience_key.clone(),
            paused: self.paused.clone(),
            text_ai: settings.clone(),
            media: brief.media.clone(),
            media_key: self.media_key.clone(),
        };
        let model = ["plan", "script", "stage", "audit"]
            .map(|r| {
                let s = settings.for_role(r);
                format!("{} / {}", s.base_url, s.model)
            })
            .join("; ");
        let (tx, receiver) = mpsc::channel();
        self.job = Some(Job {
            receiver,
            before: story.clone(),
            brief: brief.clone(),
            step,
        });
        self.status = "Подготовка…".into();
        std::thread::spawn(move || {
            let result = (|| {
                if matches!(step, Step::Stage | Step::Release)
                    && story
                        .scenes
                        .iter()
                        .any(|s| s.events.is_empty() && !brief.locked.contains(&s.id))
                {
                    providers.check_models(&brief.media, &["plan","script","stage"], true)?;
                }
                if step == Step::Plan || (brief.plan.trim().is_empty() && story.scenes.iter().all(|s| s.events.is_empty())) {
                    let _ = tx.send(Reply::Progress("План истории".into()));
                    brief.plan = production::plan(&dir, &brief, &model, &providers)?;
                }
                let story = match step {
                    Step::Plan => story,
                    Step::Script => production::screenplay(&dir, story, &brief, &model, &providers)?,
                    _ => production::produce(&dir, story, &brief, &model, &providers, &mut |s| {
                        let _ = tx.send(Reply::Progress(s));
                    })?,
                };
                if providers.paused.load(std::sync::atomic::Ordering::Acquire) {
                    return Err("Производство приостановлено.".into());
                }
                Ok((brief.plan, story))
            })();
            let _ = tx.send(Reply::Done(result));
        });
    }

    /// Фоновая работа завершается и при переключении на другую вкладку.
    pub fn poll(&mut self, ctx: &egui::Context, p: &mut Project) -> bool {
        if let Some(rx) = &self.deploy {
            match rx.try_recv() {
                Ok(result) => {
                    self.status = result.unwrap_or_else(|e| e);
                    self.deploy = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "Публикация прервана".into();
                    self.deploy = None;
                }
                _ => ctx.request_repaint_after(Duration::from_millis(250)),
            }
        }
        let Some(job) = &self.job else { return false };
        ctx.request_repaint_after(Duration::from_millis(150));
        let result = loop {
            match job.receiver.try_recv() {
                Ok(Reply::Progress(s)) => self.status = s,
                Ok(Reply::Done(r)) => break r,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => break Err("Задание прервано. Можно запустить снова.".into()),
            }
        };
        let job = self.job.take().unwrap();
        if p.story != job.before || p.brief != job.brief {
            self.status = "Автор изменил проект. Повторите запуск для текущей версии; готовые ресурсы сохранены.".into();
            return false;
        }
        match result {
            Ok((plan, story)) => {
                if matches!(job.step, Step::Stage | Step::Script) {
                    self.pending = Some((job, plan, story));
                    self.status = "Черновик готов к просмотру.".into();
                    false
                } else {
                    self.apply(p, job, plan, story)
                }
            }
            Err(e) => {
                self.status = format!("Задание остановлено: {e}");
                false
            }
        }
    }

    fn apply(&mut self, p: &mut Project, job: Job, plan: String, story: Story) -> bool {
        if job.before != p.story || job.brief != p.brief {
            self.status = "Проект изменился. Подготовьте черновик ещё раз.".into();
            return false;
        }
        let mut brief = p.brief.clone();
        brief.plan = plan;
        if let Err(e) = write_json(&p.dir.join(production::BRIEF), &brief) {
            self.status = e.to_string();
            return false;
        }
        p.brief = brief;
        p.story = story;
        if p.current_scene().is_none() {
            p.select(p.story.meta.start_scene.clone(), None);
        }
        p.rescan();
        if let Err(e) = p.save() {
            self.status = e;
            return false;
        }
        self.status = match job.step {
            Step::Plan => "План готов для редактирования.",
            Step::Script => "Сценарий доступен на графе и таймлайне.",
            Step::Stage => "Постановка сохранена. Откройте предпросмотр.",
            Step::Release => "Проект подготовлен к выпуску.",
        }
        .into();
        job.step == Step::Release
    }

    pub fn ui(&mut self, ui: &mut Ui, p: &mut Project, settings: &mut AiSettings, ai_panel: &mut crate::ai_panel::AiPanel) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Производство новеллы");
            crate::stage_import::ui(ui,p);
            let mut single=settings.for_production(&self.media_key,&self.ambience_key).single_model==Some(true);
            if ui.checkbox(&mut single,"Одна выбранная модель для всех этапов").changed(){settings.single_model=Some(single);}
            if single {
                ui.label("Модель пишет сценарий и рисует геометрические иллюстрации. Музыка и эффекты создаются в редакторе.");
                if crate::single_model::speech_available(){ui.weak("Озвучка: системный голос.");}
                else{ui.weak("Реплики будут с субтитрами. Для озвучки в Linux установите espeak-ng и перезапустите редактор.");}
            }
            ui.collapsing("Локальные модели · Ollama",|ui|{
                ui.label("qwen2.5:7b — для первого запуска; qwen2.5:14b — для более подробных сцен при достаточной памяти. Для русского диалога также попробуйте gemma3:12b.");
                ui.monospace("ollama pull qwen2.5:7b");
                ui.label("Запустите Ollama, выберите провайдера Ollama и укажите ID загруженной модели.");
            });
            ai_panel.production_connection(ui,settings,&p.brief);
            if !self.status.is_empty() { ui.strong(&self.status); }
            let ready_to_build=p.story.scenes.iter().any(|s|!s.events.is_empty()) || !p.brief.source.trim().is_empty() || !p.brief.plan.trim().is_empty();
            if ui.add_enabled(ready_to_build && self.job.is_none() && self.pending.is_none(), egui::Button::new("Создать игру и собрать ZIP")).clicked(){
                self.start(Step::Release,p,settings);
            }
            let hints=production::plan_hints(&p.brief);
            if !hints.is_empty(){
                egui::CollapsingHeader::new(format!("Подсказки по плану · {}",hints.len())).default_open(true).show(ui,|ui|{egui::ScrollArea::vertical().id_salt("plan-hints").max_height(140.0).show(ui,|ui|{for hint in &hints {ui.label(hint);}});});
            }
            ui.collapsing("Сверка с рукописью", |ui| self.coverage.ui(ui, p));
            ui.collapsing("Что готово в сценах",|ui|{
                self.frame_check(ui,p);
                for line in production::scene_resources(&p.story,&p.files){ui.label(line);}
            });

            let before = p.brief.clone();
            if !single {crate::widgets::api_key(ui, "Ключ OpenAI для графики и речи", &mut self.media_key);}
            ui.label("Рукопись или идея");
            ui.weak("Используйте заголовки Word «Глава 1», «Глава 2» или поставьте === на отдельной строке между главами. Завершённые ответы сохраняются для повторного запуска.");
            crate::widgets::manuscript_field(ui,"source",&mut p.brief.source,5,"");
            self.importer.ui(ui,&mut p.brief.source,&p.dir);
            ui.label("Закреплённые автором факты и дословные реплики");
            crate::widgets::manuscript_field(ui,"facts",&mut p.brief.facts,3,"");
            ui.push_id("import-facts",|ui|self.field_imports.entry("facts".into()).or_default().ui(ui,&mut p.brief.facts,&p.dir));
            ui.label("План сцен и развилок");
            crate::widgets::manuscript_field(ui,"plan",&mut p.brief.plan,4,"");
            ui.push_id("import-plan",|ui|self.field_imports.entry("plan".into()).or_default().ui(ui,&mut p.brief.plan,&p.dir));
            ui.label("Художественный стиль");
            ui.text_edit_singleline(&mut p.brief.style);
            ui.push_id("import-style",|ui|self.field_imports.entry("style".into()).or_default().ui(ui,&mut p.brief.style,&p.dir));
            if let Some(scene) = p.current_scene() {
                let id = scene.id.clone();
                let mut locked = p.brief.locked.contains(&id);
                if ui
                    .checkbox(&mut locked, format!("Закрепить сцену «{}»", scene.name))
                    .changed()
                {
                    if locked {
                        p.brief.locked.insert(id);
                    } else {
                        p.brief.locked.remove(&id);
                    }
                }
            }
            ui.collapsing("Модели графики и озвучки",|ui|{
                ui.checkbox(&mut p.brief.media.variants,"Создавать новые эмоции по эталонному портрету");
                if single { ui.label("Выбранная текстовая модель задаёт форму и палитру изображений."); return; }
                for (label,id) in [("Фон",&mut p.brief.media.background),("Портрет",&mut p.brief.media.portrait),("Речь",&mut p.brief.media.speech)] {
                    ui.label(label);
                    ui.text_edit_singleline(id);
                    ui.strong(format!("Настройка — {label} / {id}"));
                    let (setup, test, url) = match label {
                        "Речь" if id.starts_with("eleven_") => ("Получите ключ ElevenLabs и вставьте в поле ElevenLabs ниже.", "Выберите voice_id из библиотеки ElevenLabs и укажите его в поле голоса. Проверьте реплику героя.", "https://elevenlabs.io/docs/overview/models"),
                        "Речь" => ("Получите ключ OpenAI и вставьте в поле OpenAI ниже.", "Введите имя голоса, доступного этой Speech-модели. Проверьте произношение на короткой реплике.", "https://developers.openai.com/api/docs/guides/text-to-speech"),
                        "Портрет" => ("Получите ключ OpenAI и вставьте в поле OpenAI ниже.", "Выберите Images-модель с поддержкой прозрачного фона. Для новых эмоций включите вариант по эталонному портрету.", "https://developers.openai.com/api/docs/guides/image-generation"),
                        _ => ("Получите ключ OpenAI и вставьте в поле OpenAI ниже.", "Выберите Images-модель с выводом PNG. Задайте стиль в поле проекта и проверьте фон одной сцены.", "https://developers.openai.com/api/docs/guides/image-generation"),
                    };
                    ui.label(format!("1. {setup}"));
                    ui.hyperlink_to("Каталог и документация",url);
                    ui.label(format!("2. {test}"));
                    ui.label("3. В разделе готовности проверьте доступ к моделям, затем запустите постановку.");
                }
                ui.label("Голос по умолчанию (для новых героев)");
                ui.text_edit_singleline(&mut p.brief.media.default_voice);
                if p.brief.media.speech.starts_with("eleven_"){ui.add(egui::Slider::new(&mut p.brief.media.voice_speed,0.7..=1.2).text("Темп ElevenLabs"));}
                for c in &p.story.characters {ui.label(&c.name);ui.text_edit_singleline(p.brief.media.voices.entry(c.name.clone()).or_default());}
            });
            ui.collapsing("Инструкции ИИ по этапам",|ui|{
                for guide in crate::instructions::ALL {
                    ui.collapsing(guide.1,|ui|{
                        ui.label(guide.2);
                        ui.label("Дополнение автора для этого проекта");
                        crate::widgets::manuscript_field(ui,guide.0,p.brief.instructions.entry(guide.0.to_string()).or_default(),3,"");
                        self.field_imports.entry(format!("guide-{}",guide.0)).or_default().ui(ui,p.brief.instructions.entry(guide.0.into()).or_default(),&p.dir);
                    });
                }
            });
            if p.brief != before {
                if let Err(e) = write_json(&p.dir.join(production::BRIEF), &p.brief) {
                    self.status = e.to_string();
                }
            }
            ui.separator();

            if !single {ui.collapsing("Ключ ElevenLabs для речи и окружения", |ui| {
                crate::widgets::api_key(ui, "Ключ ElevenLabs", &mut self.ambience_key);
                ui.label("1. Создайте ключ ElevenLabs с доступом к нужной функции.");
                ui.label("2. Вставьте ключ выше. Для озвучки укажите модель eleven_… и voice_id в настройках речи.");
                ui.label("3. Запустите постановку одной сцены и прослушайте результат.");
                ui.hyperlink_to("Документация ElevenLabs", "https://elevenlabs.io/docs");
            });
            }
            let effective=settings.for_production(&self.media_key,&self.ambience_key);
            let media=p.brief.media.clone();
            self.routes.ui(ui,p,||Providers{text_ai:effective.clone(),media:media.clone(),media_key:self.media_key.clone(),ambience_key:self.ambience_key.clone(),paused:Default::default()});

            let empty = p.story.scenes.len() == 1 && p.story.scenes[0].events.is_empty();
            let ready = !empty || !p.brief.source.trim().is_empty() || !p.brief.plan.trim().is_empty();
            let busy = self.job.is_some() || self.pending.is_some();
            ui.horizontal_wrapped(|ui| {
                for (step, label, enabled) in [
                    (Step::Plan, "Создать план", !p.brief.source.trim().is_empty()),
                    (Step::Script, "Создать сценарий", ready && empty),
                    (Step::Stage, "Поставить сцены", ready),
                ] {
                    if ui
                        .add_enabled(!busy && effective.for_role(match step {Step::Plan=>"plan",Step::Script=>"script",_=>"stage"}).missing().is_none() && enabled, egui::Button::new(label))
                        .clicked()
                    {
                        self.start(step, p, settings);
                    }
                }
            });
            if let Some(hint) = settings.missing() {
                ui.weak(hint);
            }
            if self.job.is_some() {
                ui.spinner();
                if ui.button("Приостановить после текущего запроса").clicked() {
                    self.paused.store(true, std::sync::atomic::Ordering::Release);
                }
            }
            if let Some((job, _, next)) = &self.pending {
                ui.group(|ui| {
                    ui.strong("Изменения по сценам");
                    for scene in next.scenes.iter().filter(|sc| job.before.scene(&sc.id) != Some(sc)) {
                        ui.collapsing(format!("{} · {} событий", scene.name, scene.events.len()), |ui| {
                            for event in &scene.events {
                                if let vn_core::model::EventKind::Say { text, .. } = &event.kind {
                                    ui.label(text);
                                } else {
                                    ui.weak(event.kind.title());
                                }
                            }
                        });
                    }
                });
                if ui.button("Применить черновик").clicked() {
                    let (job, plan, story) = self.pending.take().unwrap();
                    self.apply(p, job, plan, story);
                } else if ui.button("Отклонить черновик").clicked() {
                    self.pending = None;
                    self.status = "Черновик отклонён.".into();
                }
            }
            ui.label(&self.status);
            ui.separator();
            ui.heading("Передача и обновление");
            if ui.button("Сохранить редактируемый проект (.zip)").clicked() {
                if let Some(dest) = rfd::FileDialog::new()
                    .add_filter("ZIP", &["zip"])
                    .set_file_name("project.zip")
                    .save_file()
                {
                    self.status = p
                        .save()
                        .and_then(|_| production::archive_project(&p.dir, &dest))
                        .map(|_| format!("Проект сохранён: {}", dest.display()))
                        .unwrap_or_else(|e| e);
                }
            }
            if ui.button("Проверить сохранение игрока (.json)").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                    let checked = fs::read_to_string(path)
                        .map_err(|e| e.to_string())
                        .and_then(|s| parse_save(&s).map_err(|e| e.to_string()))
                        .and_then(|s| Runtime::restore(p.story.clone(), s).map_err(|e| e.to_string()));
                    self.status = match checked {
                        Ok((rt, how)) => format!("Сохранение совместимо ({how:?}). Сцена: {}", rt.state.scene),
                        Err(e) => e,
                    };
                }
            }
            ui.collapsing("Публикация на сайте Netlify", |ui| {
                ui.add(TextEdit::singleline(&mut self.site).hint_text("ID сайта Netlify"));
                ui.add(
                    TextEdit::singleline(&mut self.token)
                        .password(true)
                        .hint_text("Токен Netlify"),
                );
                if ui
                    .add_enabled(
                        self.deploy.is_none() && !self.site.trim().is_empty() && !self.token.trim().is_empty(),
                        egui::Button::new("Собрать и опубликовать на этом сайте"),
                    )
                    .clicked()
                {
                    let archive = (|| -> Result<(PathBuf,String), String> {
                        let report = crate::release_report::Report::preflight(&p.dir, &p.story, &p.brief)?;
                        p.save()?;
                        let build = vn_store::export::export_web(&p.dir, &p.story)?;
                        let mut name = build.into_os_string();
                        name.push(".zip");
                        Ok((name.into(),report))
                    })();
                    match archive {
                        Err(e) => self.status = e,
                        Ok((path,report)) => {
                            let (tx, rx) = mpsc::channel();
                            self.deploy = Some(rx);
                            let (site, token) = (self.site.clone(), self.token.clone());
                            self.status = "Публикация…".into();
                            std::thread::spawn(move || {
                                let _ = tx.send(production::publish_netlify(&path, &site, &token).map(|url|format!("{url}\n{report}")));
                            });
                        }
                    }
                }
            });
        });
    }
}
