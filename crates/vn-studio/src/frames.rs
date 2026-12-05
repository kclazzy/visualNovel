//! Visible frames sampled from the real player, including inherited backgrounds.
use std::collections::{BTreeSet, HashSet};
use vn_core::{
    model::*,
    runtime::{Pending, Runtime},
};

#[derive(Clone)]
pub struct Frame {
    pub scene: SceneId,
    pub event: Option<EventId>,
    choices: Vec<OptionId>,
    route: String,
    step: usize,
    image: Option<String>,
}

impl Frame {
    pub fn label(&self, story: &Story) -> String {
        let name = story.scene(&self.scene).map_or("?", |s| s.name.as_str());
        let issue = self.image.as_ref().map_or_else(
            || "нет фона".to_string(),
            |f| format!("отсутствует файл фона «{f}»"),
        );
        format!("{name} → {} → {issue}", self.route)
    }
    pub fn replay(&self, story: &Story) -> Option<Runtime> {
        let mut rt = Runtime::new(story.clone());
        let mut choices = self.choices.iter();
        for _ in 0..self.step {
            if matches!(rt.pending(), Pending::Choice) {
                if !rt.choose(choices.next()?) {
                    return None;
                }
            } else {
                rt.advance();
            }
        }
        (rt.state.scene == self.scene && rt.state.event == self.event && choices.next().is_none())
            .then_some(rt)
    }
}

#[derive(Default)]
pub struct Report {
    pub frames: Vec<Frame>,
    pub notes: Vec<String>,
}
pub fn inspect(story: &Story, files: &BTreeSet<String>) -> Report {
    let (mut report, result) = inspect_routes(story, files);
    match result {
        Ok(routes) => {
            report.notes.extend(routes.notes);
            report.notes.extend(routes.failures);
        }
        Err(e) => report.notes.push(e),
    }
    report
}

pub(crate) fn inspect_routes(story: &Story, files: &BTreeSet<String>) -> (Report, Result<crate::routes::Routes,String>) {
    let mut report = Report::default();
    let mut seen = HashSet::new();
    let mut overflow = false;
    let result = crate::routes::observe(story, None, |rt, step| {
        if !matches!(
            rt.pending(),
            Pending::Choice
                | Pending::Text
                | Pending::Wait(_)
                | Pending::Ended(_)
                | Pending::Wardrobe(_)
        ) || rt.state.stage.black
        {
            return;
        }
        let image = &rt.state.stage.background;
        if image.as_ref().is_some_and(|s| files.contains(s)) {
            return;
        }
        if report.frames.len() >= 256 {
            overflow = true;
            return;
        }
        let choices: Vec<_> = rt.state.choices.iter().map(|c| c.option.clone()).collect();
        if !seen.insert((
            rt.state.scene.clone(),
            rt.state.event.clone(),
            choices.clone(),
            image.clone(),
        )) {
            return;
        }
        let labels: Vec<_> = rt.state.choices.iter().map(|c| c.text.as_str()).collect();
        report.frames.push(Frame {
            scene: rt.state.scene.clone(),
            event: rt.state.event.clone(),
            choices,
            step,
            route: if labels.is_empty() {
                "До первого выбора".into()
            } else {
                labels.join(" → ")
            },
            image: image.clone(),
        });
    });
    if overflow {
        report
            .notes
            .push("Показаны первые 256 проблемных кадров.".into());
    }
    (report, result)
}
