//! Проигрывание альтернатив и канон конкретного финала.
use crate::production::{Brief, Cloud};
use serde::{Deserialize, Serialize};
use vn_core::{
    model::*,
    runtime::{Pending, Runtime},
    save::SaveFile,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Route {
    pub key: String,
    pub ending: String,
    pub choices: Vec<String>,
    pub transcript: Vec<(SceneId, String)>,
    pub vars: Vars,
    pub inventory: Vec<ItemId>,
    pub outfit: std::collections::BTreeMap<SlotId, ItemId>,
}
impl Route {
    pub fn label(&self) -> String {
        if self.choices.is_empty() {
            self.ending.clone()
        } else {
            format!("{} — {}", self.ending, self.choices.join(" → "))
        }
    }
}

#[derive(Default)]
pub struct Routes {
    pub paths: Vec<Route>,
    pub notes: Vec<String>,
    pub failures: Vec<String>,
}

pub fn explore(story: &Story, save: Option<&SaveFile>) -> Result<Routes, String> {
    use std::collections::VecDeque;
    // Replay a sequence of choices so the queue holds only IDs, never whole projects.
    let mut queue = VecDeque::from([Vec::<OptionId>::new()]);
    let mut result = Routes::default();
    let mut budget = 100_000usize;
    while let Some(script) = queue.pop_front() {
        let mut rt = if let Some(save) = save {
            Runtime::restore(story.clone(), save.clone()).map_err(|e| e.to_string())?.0
        } else {
            Runtime::new(story.clone())
        };
        let mut cursor = 0;
        let mut transcript = Vec::new();
        // Старое сохранение не содержит ID сцены у строк журнала. Оставляем этот контекст явно помеченным.
        if save.is_some() {
            for line in &rt.state.backlog {
                transcript.push((SceneId::from("save-log"), format!("{}: {}", line.speaker, line.text)))
            }
        }
        let mut steps = 0;
        loop {
            if budget == 0 || result.paths.len() >= 64 {
                result
                    .notes
                    .push("Достигнут предел обзора (64 финальных маршрута или 100 000 шагов).".into());
                return Ok(result);
            }
            if steps >= 10000 || cursor >= 128 {
                result.notes.push(format!("Предел длины пути около сцены {}", rt.state.scene));
                break;
            }
            steps += 1;
            budget -= 1;
            match rt.pending() {
                Pending::Ended(end) => {
                    result.paths.push(Route {
                        key: serde_json::to_string(&(&rt.state.choices, &rt.state.scene, &rt.state.event)).unwrap(),
                        ending: end.clone(),
                        choices: rt.state.choices.iter().map(|o| o.text.clone()).collect(),
                        transcript,
                        vars: rt.state.vars,
                        inventory: rt.state.unlocked.into_iter().collect(),
                        outfit: rt.state.outfit,
                    });
                    break;
                }
                Pending::Error(e) => {
                    result.failures.push(format!("{}: {e}", rt.state.scene));
                    break;
                }
                Pending::Choice => {
                    let options: Vec<_> = rt.options().iter().map(|o| o.id.clone()).collect();
                    if options.is_empty() {
                        result.failures.push(format!("Пустой выбор в {}", rt.state.scene));
                        break;
                    }
                    if cursor == script.len() {
                        for id in options {
                            if queue.len() >= 256 {
                                result.notes.push("Очередь альтернатив заполнена; охват частичный.".into());
                                break;
                            }
                            let mut next = script.clone();
                            next.push(id);
                            queue.push_back(next);
                        }
                        break;
                    }
                    rt.choose(&script[cursor]);
                    cursor += 1;
                }
                Pending::Text => {
                    if let Some(EventKind::Say { speaker, text, .. }) = rt.current_event().map(|e| &e.kind) {
                        let who = speaker
                            .as_ref()
                            .and_then(|id| story.character(id))
                            .map_or("Автор", |c| c.name.as_str());
                        transcript.push((rt.state.scene.clone(), format!("{who}: {text}")));
                    }
                    rt.advance();
                }
                _ => rt.advance(),
            }
        }
    }
    result.notes.sort();
    result.notes.dedup();
    Ok(result)
}

pub fn dossier(route: &Route, brief: &Brief) -> String {
    format!(
        "Факты этого маршрута: {}\nОбщие факты автора: {}\nПройденный маршрут и финальное состояние:\n{}",
        brief.route_facts.get(&route.key).map(String::as_str).unwrap_or(""),
        brief.facts,
        serde_json::to_string(route).expect("route serializes")
    )
}

pub fn audit(routes: &[Route], brief: &Brief, cloud: &impl Cloud) -> Result<String, String> {
    let mut reports = Vec::new();
    for route in routes {
        let prompt = crate::instructions::AUDIT.prompt(brief, &dossier(route, brief));
        let report = cloud.text(
            "Ты редактор непрерывности. Верни редакторский отчёт на языке проекта.",
            &prompt,
        )?;
        reports.push(format!("{}\n{report}", route.label()));
    }
    Ok(reports.join("\n\n"))
}

pub fn sequel(original: &Story, routes: &[Route], brief: &Brief, cloud: &impl Cloud) -> Result<(Story, Brief), String> {
    use vn_core::draft;
    if routes.is_empty() {
        return Err("Выберите хотя бы один маршрут.".into());
    }
    let mut next = Story::new(&format!("{} — Часть 2", original.meta.name));
    next.characters = original.characters.clone();
    next.variables = original.variables.clone();
    next.wardrobe = original.wardrobe.clone();
    let start = next.scenes[0].id.clone();
    // Сохраняем старт при добавлении первой арки.
    next.scenes[0]
        .events
        .push(Event::new(EventKind::End { title: String::new() }));
    let mut options = Vec::new();
    let mut notes = Brief {
        instructions: brief.instructions.clone(),
        style: brief.style.clone(),
        facts: brief.facts.clone(),
        media: brief.media.clone(),
        ..Default::default()
    };
    for route in routes {
        let state = dossier(route, brief);
        let summary=cloud.text("Составь сводку канона для второй части только по этому прохождению: кто жив, отношения, знания по персонажам, предметы, обещания. Укажи источники и неизвестное. Предложи арку следующей части.",&crate::instructions::CANON.prompt(brief,&state))?;
        let prompt=format!("Напиши следующую часть по канону этого единственного маршрута. Сохрани имена и последствия. Добавь выборы и финал.\n{state}\n{summary}");
        let draft = draft::parse_draft(&cloud.text(draft::SYSTEM_PROMPT, &crate::instructions::SEQUEL.prompt(brief, &prompt))?)?;
        draft::validate_exits(&draft)?;
        let added = draft::apply_draft(&mut next, &draft);
        let reachable = vn_core::analysis::reachable(&next, &added[0]);
        if !added.iter().all(|id| reachable.contains(id)) || vn_core::analysis::endings_from(&next, &added[0]).is_empty() {
            return Err("В продолжении есть недостижимые сцены или отсутствует финал.".into());
        }
        let mut entry = Scene::new(&format!("После финала «{}»", route.ending));
        for (name, value) in &route.vars {
            if next.variables.iter().any(|v| &v.name == name) {
                entry.events.push(Event::new(EventKind::SetVar(VarOp {
                    var: name.clone(),
                    value: value.clone(),
                    action: VarAction::Set,
                })));
            }
        }
        for item in &route.inventory {
            if next.item(item).is_some() {
                entry.events.push(Event::new(EventKind::UnlockItem { item: item.clone() }));
            }
        }
        for (slot, item) in &route.outfit {
            if next.item(item).is_some() {
                entry.events.push(Event::new(EventKind::SetOutfit {
                    slot: slot.clone(),
                    item: Some(item.clone()),
                }));
            }
        }
        entry.events.push(Event::new(EventKind::Goto { scene: added[0].clone() }));
        options.push(ChoiceOption::new(&route.label(), Some(entry.id.clone())));
        next.scenes.push(entry);
        notes.canon.push(format!("{}\n{state}\n{summary}", route.label()));
        notes.plan.push_str(&format!("{}\n{summary}\n\n", route.label()));
    }
    next.scene_mut(&start).unwrap().events[0].kind = if options.len() == 1 {
        EventKind::Goto {
            scene: options.remove(0).goto.unwrap(),
        }
    } else {
        EventKind::Choice {
            prompt: "Как закончилась первая часть?".into(),
            options,
        }
    };
    Ok((next, notes))
}

pub fn write_sequel(
    parent: &std::path::Path,
    original: &std::path::Path,
    story: &Story,
    brief: &Brief,
) -> Result<std::path::PathBuf, String> {
    use vn_store::{fsutil, project};
    let err = |e: std::io::Error| e.to_string();
    let tmp = tempfile::tempdir_in(parent).map_err(err)?;
    project::save(tmp.path(), story)?;
    let root = original.canonicalize().map_err(err)?;
    for rel in story.assets_used() {
        if !rel.starts_with("assets/")
            || std::path::Path::new(&rel)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("Некорректная ссылка на ресурс".into());
        }
        let src = root.join(&rel).canonicalize().map_err(err)?;
        if !src.starts_with(&root) {
            return Err("Ресурс расположен за пределами проекта".into());
        }
        let dest = tmp.path().join(rel);
        std::fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
        std::fs::copy(src, dest).map_err(err)?;
    }
    fsutil::write_json(&tmp.path().join(crate::production::BRIEF), brief).map_err(err)?;
    crate::production::verify(tmp.path(), story)?;
    let dest = parent.join(format!("{}-{}", fsutil::safe_name(&story.meta.name), story.meta.id));
    if dest.exists() {
        return Err("Папка продолжения уже существует".into());
    }
    std::fs::rename(tmp.path(), &dest).map_err(err)?;
    Ok(dest)
}
