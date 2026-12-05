use crate::production::Cloud;
use crate::{
    app::Project,
    production::{self, Brief, Providers},
    routes::{self, Route, Routes},
};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use vn_core::{model::Story, save::parse_save};

enum ResultData {
    Paths(Routes),
    Audit(String),
    Chapter(Story, Brief, PathBuf),
    Info(String),
    Release(crate::release_report::Report),
}
#[derive(Default)]
pub struct RoutePanel {
    job: Option<Receiver<Result<ResultData, String>>>,
    baseline: Option<(Story, Brief)>,
    routes: Routes,
    selected: BTreeSet<usize>,
    notes: Vec<String>,
    pub message: String,
    pub ready: Option<PathBuf>,
    pub open: Option<PathBuf>,
}
impl RoutePanel {
    fn launch(&mut self, p: &Project, f: impl FnOnce() -> Result<ResultData, String> + Send + 'static) {
        self.baseline = Some((p.story.clone(), p.brief.clone()));
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        self.message = "Выполняется…".into();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }
    fn poll(&mut self, ui: &egui::Ui, p: &mut Project) {
        let Some(rx) = &self.job else { return };
        ui.ctx().request_repaint_after(Duration::from_millis(120));
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Задание прервано".into()),
        };
        self.job = None;
        if self.baseline.as_ref().is_some_and(|(s, b)| s != &p.story || b != &p.brief) {
            self.message = "Проект изменился. Обновите список маршрутов.".into();
            self.routes = Routes::default();
            return;
        }
        self.message = match result {
            Err(e) => e,
            Ok(ResultData::Info(s)) => s,
            Ok(ResultData::Release(report)) => match report.save(&p.dir) {
                Ok(()) => report.text,
                Err(e) => e,
            },
            Ok(ResultData::Paths(r)) => {
                self.routes = r;
                self.selected.clear();
                self.notes = self
                    .routes
                    .paths
                    .iter()
                    .map(|r| p.brief.route_facts.get(&r.key).cloned().unwrap_or_default())
                    .collect();
                if self.routes.paths.len() == 1 {
                    self.selected.insert(0);
                }
                self.routes.summary(&p.story)
            }
            Ok(ResultData::Audit(report)) => {
                p.brief.audit = report;
                match vn_store::fsutil::write_json(&p.dir.join(production::BRIEF), &p.brief) {
                    Ok(()) => "Аудит завершён".into(),
                    Err(e) => e.to_string(),
                }
            }
            Ok(ResultData::Chapter(s, b, parent)) => match routes::write_sequel(&parent, &p.dir, &s, &b) {
                Ok(path) => {
                    self.ready = Some(path.clone());
                    format!("Вторая часть создана: {}", path.display())
                }
                Err(e) => e,
            },
        };
        self.baseline = Some((p.story.clone(), p.brief.clone()));
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, p: &mut Project, providers: impl Fn() -> Providers) {
        self.poll(ui, p);
        if self.job.is_none() && self.baseline.as_ref().is_some_and(|(s, b)| s != &p.story || b != &p.brief) {
            self.routes = Routes::default();
            self.selected.clear();
            self.baseline = None;
        }
        ui.collapsing(
            "Готовность проекта и проверка подключений",
            |ui| {
                for line in production::scene_resources(&p.story, &p.files) {
                    ui.label(line);
                }
                if ui.add_enabled(self.job.is_none(), egui::Button::new("Сформировать отчёт перед выпуском")).clicked() {
                    let (dir,story,brief) = (p.dir.clone(),p.story.clone(),p.brief.clone());
                    self.launch(p, move || {
                        let report = crate::release_report::Report::inspect(&dir, &story, &brief);
                        Ok(ResultData::Release(report))
                    });
                }
                if ui.add_enabled(self.job.is_none(),egui::Button::new("Испытать ИИ-аудитора · 2 запроса")).on_hover_text("Отправляет две короткие контрольные истории выбранной модели аудита. Облачный сервис может списать средства.").clicked() {
                    let cloud = providers();
                    self.launch(p,move || {
                        let brief = Brief::default();
                        let mut report = String::new();
                        for (name,first) in [("Дом","Я отдал единственный ключ и ушёл без него."),("Сад","Я положил единственный ключ в карман.")] {
                            let episode = format!("Между сценами других событий нет. Сцена 1. Лев: «{first}» Сцена 2. Лев: «Я достал тот же ключ из кармана и открыл дверь».");
                            let reply = cloud.text("Ты редактор непрерывности.",&crate::instructions::AUDIT.prompt(&brief,&episode))?;
                            report.push_str(&format!("{name}\n{reply}\n\n"));
                        }
                        report.push_str("Ответ для сверки: в «Доме» пропущено возвращение ключа. В «Саду» обе реплики согласуются.");
                        Ok(ResultData::Info(report))
                    });
                }
                if ui
                    .add_enabled(
                        self.job.is_none(),
                        egui::Button::new("Подготовить описание и замечания к выпуску"),
                    )
                    .clicked()
                {
                    let cloud = providers();
                    let payload = format!(
                        "{}\nОписание: {}\nПлан: {}\nМатериалы: {:?}\nПоследний отчёт автора: {}",
                        p.story.meta.name,
                        p.story.meta.description,
                        p.brief.plan,
                        production::readiness(&p.story, &p.files),
                        p.brief.audit
                    );
                    let prompt = crate::instructions::RELEASE.prompt(&p.brief, &payload);
                    self.launch(p, move || {
                        cloud
                            .text("Ты выпускающий редактор визуальной новеллы.", &prompt)
                            .map(ResultData::Info)
                    });
                }
                if ui
                    .add_enabled(self.job.is_none(), egui::Button::new("Проверить доступ к моделям"))
                    .clicked()
                {
                    let cloud = providers();
                    let media = p.brief.media.clone();
                    self.launch(p, move || {
                        cloud.check_models(&media, &["plan","script","stage","audit"], true)?;
                        Ok(ResultData::Info(
                            "Модели доступны в каталогах. Оплачиваемая генерация не запускалась.".into(),
                        ))
                    });
                }
            },
        );
        ui.collapsing("Сюжетный аудит и вторая часть", |ui| {
            let busy = self.job.is_some();
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy, egui::Button::new("Найти маршруты к финалам")).clicked() {
                    let story = p.story.clone();
                    self.launch(p, move || routes::explore(&story, None).map(ResultData::Paths));
                }
                if ui.add_enabled(!busy, egui::Button::new("От сохранения игрока…")).clicked() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                        let story = p.story.clone();
                        self.launch(p, move || {
                            let save = parse_save(&std::fs::read_to_string(path).map_err(|e| e.to_string())?)
                                .map_err(|e| e.to_string())?;
                            routes::explore(&story, Some(&save)).map(ResultData::Paths)
                        });
                    }
                }
            });
            for msg in self.routes.notes.iter().chain(&self.routes.failures) {
                ui.label(msg);
            }
            for (i, r) in self.routes.paths.iter().enumerate() {
                let mut selected = self.selected.contains(&i);
                if ui.checkbox(&mut selected, r.label()).changed() {
                    if selected {
                        self.selected.insert(i);
                    } else {
                        self.selected.remove(&i);
                    }
                }
                if selected {
                    ui.push_id(i, |ui| {
                        ui.collapsing("Проверить канон маршрута", |ui| {
                            ui.label(routes::dossier(r, &p.brief));
                            ui.label("Уточнения автора для этого маршрута");
                            ui.text_edit_multiline(&mut self.notes[i]);
                        })
                    });
                }
            }
            if !busy && !self.selected.is_empty() && ui.button("Сохранить факты выбранных маршрутов").clicked()
            {
                for i in &self.selected {
                    p.brief
                        .route_facts
                        .insert(self.routes.paths[*i].key.clone(), self.notes[*i].clone());
                }
                if let Err(e) = vn_store::fsutil::write_json(&p.dir.join(production::BRIEF), &p.brief) {
                    self.message = e.to_string();
                }
                self.baseline = Some((p.story.clone(), p.brief.clone()));
            }
            let paths: Vec<Route> = self
                .selected
                .iter()
                .filter_map(|i| {
                    self.routes.paths.get(*i).cloned().map(|mut r| {
                        if !self.notes[*i].trim().is_empty() && p.brief.route_facts.get(&r.key) != Some(&self.notes[*i]) {
                            r.transcript.push(("author".into(), self.notes[*i].clone()));
                        }
                        r
                    })
                })
                .collect();
            let enabled = !busy && !paths.is_empty();
            if ui
                .add_enabled(enabled, egui::Button::new("Проверить логику выбранных маршрутов"))
                .clicked()
            {
                let (paths, b, cloud) = (paths.clone(), p.brief.clone(), providers());
                self.launch(p, move || routes::audit(&paths, &b, &cloud).map(ResultData::Audit));
            }
            if ui
                .add_enabled(enabled, egui::Button::new("Создать вторую часть в новой папке…"))
                .clicked()
            {
                if let Some(parent) = rfd::FileDialog::new().pick_folder() {
                    let (s, b, cloud) = (p.story.clone(), p.brief.clone(), providers());
                    self.launch(p, move || {
                        let (next, brief) = routes::sequel(&s, &paths, &b, &cloud)?;
                        Ok(ResultData::Chapter(next, brief, parent))
                    });
                }
            }
            if !p.brief.audit.is_empty() {
                ui.collapsing("Последний отчёт ИИ", |ui| {
                    ui.label(&p.brief.audit);
                });
            }
            for canon in &p.brief.canon {
                ui.collapsing(canon.lines().next().unwrap_or("Канон"), |ui| {
                    ui.label(canon);
                });
            }
        });
        if let Some(path) = &self.ready {
            if ui.button("Открыть созданную вторую часть").clicked() {
                match p.save() {
                    Ok(()) => self.open = Some(path.clone()),
                    Err(e) => self.message = e,
                };
            }
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
    }
}
