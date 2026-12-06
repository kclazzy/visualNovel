//! Проигрывание альтернатив и канон конкретного финала.
use crate::production::{Brief, Cloud};
use serde::{Deserialize, Serialize};
use vn_core::{
    model::*,
    runtime::{ChoiceRecord, Pending, Runtime},
    save::SaveFile,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Route {
    pub key: String,
    pub ending: String,
    pub end_event: Option<EventId>,
    pub end_scene: SceneId,
    pub decisions: Vec<OptionId>,
    pub choices: Vec<String>,
    pub transcript: Vec<(SceneId, String)>,
    #[serde(default)]
    pub visited: std::collections::BTreeSet<SceneId>,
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

fn stable_key(choices: &[ChoiceRecord], scene: &SceneId, event: &Option<EventId>) -> String {
    let ids: Vec<_> = choices.iter().map(|c| (&c.scene, &c.event, &c.option)).collect();
    serde_json::to_string(&(ids, scene, event)).expect("route IDs serialize")
}

pub fn migrate_facts(brief: &mut Brief) {
    for (old, note) in std::mem::take(&mut brief.route_facts) {
        let key = serde_json::from_str::<(Vec<ChoiceRecord>, SceneId, Option<EventId>)>(&old)
            .map(|(choices, scene, event)| stable_key(&choices, &scene, &event))
            .unwrap_or(old);
        let entry = brief.route_facts.entry(key).or_default();
        if entry != &note {
            if !entry.is_empty() {
                entry.push('\n');
            }
            entry.push_str(&note);
        }
    }
}

/// В старых продолжениях входы подписаны так же, как сохранённые досье.
pub(crate) fn restore_canon_links(story: &Story, brief: &mut Brief) {
    if brief.canon.is_empty() || !brief.canon_scenes.is_empty() { return; }
    let Some(start) = story.meta.start_scene.as_ref().and_then(|id| story.scene(id)) else { return };
    let entries: Vec<_> = match start.events.first().map(|e| &e.kind) {
        Some(EventKind::Goto { scene }) if brief.canon.len() == 1 => vec![(scene, 0)],
        Some(EventKind::Choice { options, .. }) => options.iter().filter_map(|o| {
            let mut matching = brief.canon.iter().enumerate().filter(|(_, s)| s.lines().next() == Some(&o.text));
            let (index, _) = matching.next()?;
            if matching.next().is_some() { return None; }
            Some((o.goto.as_ref()?, index))
        }).collect(),
        _ => return,
    };
    if entries.len() != brief.canon.len() { return; }
    let mut groups = std::collections::BTreeMap::<_,std::collections::BTreeSet<_>>::new();
    for (scene, index) in entries {
        for id in vn_core::analysis::reachable(story, scene) {
            groups.entry(id).or_default().insert(index);
        }
    }
    for (id, owners) in groups {
        if owners.len() == 1 { brief.canon_scenes.insert(id, *owners.first().unwrap()); }
    }
    // Старый генератор складывал сводки всех альтернатив в общий план.
    let mut generated = String::new();
    for entry in &brief.canon {
        let Some((_, json)) = entry.split_once("\n{\"key\":") else { return };
        let Some((_, summary)) = json.split_once('\n') else { return };
        generated.push_str(&format!("{}\n{summary}\n\n", entry.lines().next().unwrap_or("")));
    }
    if brief.plan == generated { brief.plan.clear(); }
}

/// Повторяем выборы до входа в нужную сцену. Более поздние реплики и выборы в контекст не попадают.
pub fn history_at(story: &Story, route: &Route, target: &SceneId, brief: &Brief) -> Option<String> {
    history_at_event(story,route,target,None,brief)
}

pub(crate) fn history_at_event(story: &Story, route: &Route, target: &SceneId, event: Option<&EventId>, brief: &Brief) -> Option<String> {
    let mut rt = Runtime::new(story.clone());
    let mut decisions = route.decisions.iter();
    let mut canon = None;
    for _ in 0..10_000 {
        canon = scene_canon(brief, &rt.state.scene).or(canon);
        if &rt.state.scene == target && event.is_none_or(|id|rt.state.event.as_ref()==Some(id)) {
            let endpoint = if target == &route.end_scene {
                brief.route_facts.get(&route.key)
            } else {
                None
            };
            return Some(format!("Канон предыдущей части: {}\nОбщие факты: {}\nПлан: {}\nСостояние при входе: {}\nФакты автора о финале этого пути (могут относиться к более поздним событиям): {}",
                canon.unwrap_or(""), brief.facts, brief.plan, serde_json::to_string(&(&rt.state.backlog,&rt.state.choices,&rt.state.vars,&rt.state.unlocked,&rt.state.outfit)).ok()?, endpoint.map(String::as_str).unwrap_or("")));
        }
        match rt.pending() {
            Pending::Ended(_) | Pending::Error(_) => return None,
            Pending::Choice => {
                if !rt.choose(decisions.next()?) {
                    return None;
                }
            }
            _ => rt.advance(),
        }
    }
    None
}

impl Routes {
    pub fn summary(&self, story: &Story) -> String {
        let mut lines = vec![format!("Прохождений до финала: {}.", self.paths.len())];
        for scene in &story.scenes {
            for e in &scene.events {
                if let EventKind::End { title } = &e.kind {
                    if !self
                        .paths
                        .iter()
                        .any(|r| r.end_scene == scene.id && r.end_event.as_ref() == Some(&e.id))
                    {
                        lines.push(format!("Не достигнут финал «{title}» в сцене «{}».", scene.name));
                    }
                }
            }
        }
        lines.extend(self.notes.iter().cloned());
        lines.extend(self.failures.iter().cloned());
        lines.join("\n")
    }
}

pub fn explore(story: &Story, save: Option<&SaveFile>) -> Result<Routes, String> {
    observe(story,save,|_,_|{})
}

pub(crate) fn observe(story:&Story, save:Option<&SaveFile>, mut frame:impl FnMut(&Runtime,usize)) -> Result<Routes,String>{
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
        let mut visited = std::collections::BTreeSet::new();
        for record in &rt.state.choices {
            visited.insert(record.scene.clone());
            let event = story.scene(&record.scene).and_then(|s| s.events.iter().find(|e| e.id == record.event));
            if let Some(EventKind::Choice { options, .. }) = event.map(|e| &e.kind) {
                if let Some(target) = options.iter().find(|o| o.id == record.option).and_then(|o| o.goto.clone()) {
                    visited.insert(target);
                }
            }
        }
        // Старое сохранение не содержит ID сцены у строк журнала. Оставляем этот контекст явно помеченным.
        if save.is_some() {
            let already_visible = matches!(rt.pending(), Pending::Text) && rt.state.backlog.last().is_some_and(|last|
                matches!(rt.current_event().map(|e| &e.kind), Some(EventKind::Say { text, .. }) if last.text == vn_core::view::plain_text(text, &rt.state.vars)));
            let previous = rt.state.backlog.len() - usize::from(already_visible);
            for line in &rt.state.backlog[..previous] {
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
            if cursor == script.len() { frame(&rt, steps); }
            steps += 1;
            budget -= 1;
            visited.insert(rt.state.scene.clone());
            match rt.pending() {
                Pending::Ended(end) => {
                    result.paths.push(Route {
                        key: stable_key(&rt.state.choices, &rt.state.scene, &rt.state.event),
                        end_event: rt.state.event.clone(),
                        end_scene: rt.state.scene.clone(),
                        decisions: rt.state.choices.iter().map(|c| c.option.clone()).collect(),
                        ending: end.clone(),
                        choices: rt.state.choices.iter().map(|o| o.text.clone()).collect(),
                        transcript,
                        visited,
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
                        transcript.push((rt.state.scene.clone(), format!("{who}: {}", vn_core::view::plain_text(text, &rt.state.vars))));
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

pub(crate) fn scene_canon<'a>(brief: &'a Brief, scene: &SceneId) -> Option<&'a str> {
    brief.canon_scenes.get(scene).and_then(|index| brief.canon.get(*index)).map(String::as_str)
}

fn inherited_canon(brief: &Brief, route: &Route) -> String {
    let ids: std::collections::BTreeSet<_> = route.visited.iter().chain([&route.end_scene])
        .filter_map(|scene| brief.canon_scenes.get(scene)).collect();
    ids.into_iter().filter_map(|index| brief.canon.get(*index)).map(String::as_str).collect::<Vec<_>>().join("\n")
}

pub fn dossier(route: &Route, brief: &Brief) -> String {
    format!(
        "Канон предыдущей части для этого пути:\n{}\nФакты этого маршрута: {}\nОбщие факты автора: {}\nПройденный маршрут и финальное состояние:\n{}",
        inherited_canon(brief, route),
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
    next.meta.text.clone_from(&original.meta.text);
    next.meta.author.clone_from(&original.meta.author);
    next.meta.resolution = original.meta.resolution;
    next.meta.fullscreen = original.meta.fullscreen;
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
        draft::validate_rules(&draft, &next)?;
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
        let canon_index = notes.canon.len();
        for id in added.iter().chain([&entry.id]) {
            notes.canon_scenes.insert(id.clone(), canon_index);
        }
        next.scenes.push(entry);
        notes.canon.push(format!("{}\nИсточник: {} · {} · {}\n{state}\n{summary}", route.label(), original.meta.name, original.meta.version, original.meta.id));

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
    crate::production::verify_draft(tmp.path(), story)?;
    let dest = parent.join(format!("{}-{}", fsutil::safe_name(&story.meta.name), story.meta.id));
    if dest.exists() {
        return Err("Папка продолжения уже существует".into());
    }
    std::fs::rename(tmp.path(), &dest).map_err(err)?;
    Ok(dest)
}
