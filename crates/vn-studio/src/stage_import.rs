use crate::app::Project;
use std::path::Path;
use vn_core::{draft, model::*};
use vn_store::project::{self, AssetKind};

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Story,
    Sprite,
    Background,
    Music,
    Effect,
    Voice,
    Variables,
    Interface,
}
impl Part {
    fn asset(self) -> Option<AssetKind> {
        match self {
            Self::Sprite => Some(AssetKind::Character),
            Self::Background => Some(AssetKind::Background),
            Self::Music => Some(AssetKind::Music),
            Self::Effect | Self::Voice => Some(AssetKind::Sound),
            _ => None,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Story => "Готовая история или новая ветка (TXT / JSON)",
            Self::Sprite => "Спрайт или эмоция героя",
            Self::Background => "Фон сцены",
            Self::Music => "Музыка сцены",
            Self::Effect => "Звуковой эффект",
            Self::Voice => "Озвучка выбранной реплики",
            Self::Variables => "Переменные (JSON)",
            Self::Interface => "Положение панели реплик (JSON)",
        }
    }
}

pub(crate) fn ui(ui: &mut egui::Ui, p: &mut Project) {
    ui.menu_button("Импорт материалов по этапам", |ui| {
        ui.label(format!(
            "Сцена: {}",
            p.current_scene().map_or("—", |s| &s.name)
        ));
        let name = p
            .character
            .as_ref()
            .and_then(|id| p.story.character(id))
            .map_or("новый герой из имени файла", |c| {
                &c.name
            });
        ui.label(format!("Персонаж: {name}"));
        for part in [
            Part::Story,
            Part::Sprite,
            Part::Background,
            Part::Music,
            Part::Effect,
            Part::Voice,
            Part::Variables,
            Part::Interface,
        ] {
            if ui.button(part.title()).clicked() {
                let extensions = if part == Part::Story {
                    &["json", "txt"][..]
                } else {
                    part.asset().map_or(&["json"][..], |k| k.extensions())
                };
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(part.title(), extensions)
                    .pick_file()
                {
                    p.status = match apply(p, part, &path) {
                        Ok(()) => format!("Импортировано: {}. Отмена — Ctrl+Z.", part.title()),
                        Err(e) => e,
                    };
                }
                ui.close();
            }
        }
    });
}

fn apply(p: &mut Project, part: Part, path: &Path) -> Result<(), String> {
    let scene = p.scene.clone().ok_or("Выберите сцену.")?;
    let index = p.event_index();
    if let Some(kind) = part.asset() {
        if part == Part::Voice
            && !index
                .and_then(|i| p.story.scene(&scene)?.events.get(i))
                .is_some_and(|e| matches!(e.kind, EventKind::Say { .. }))
        {
            return Err("Выберите реплику на таймлайне, затем импортируйте озвучку.".into());
        }
        if kind.is_audio() {
            if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > 128 * 1024 * 1024 {
                return Err("Аудиофайл превышает 128 МиБ.".into());
            }
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            vn_store::media::validate(
                path.to_str().ok_or("Недопустимый путь аудиофайла.")?,
                &bytes,
            )?;
        }
        let file = project::import_asset(&p.dir, kind, path)?;
        p.files.insert(file.clone());
        if part == Part::Sprite {
            let stem = path.file_stem().and_then(|n| n.to_str()).unwrap_or("Герой");
            let id = p
                .character
                .clone()
                .filter(|id| p.story.character(id).is_some())
                .unwrap_or_else(|| {
                    let c = Character::new(stem);
                    let id = c.id.clone();
                    p.story.characters.push(c);
                    id
                });
            let actor = p.story.characters.iter_mut().find(|c| c.id == id).unwrap();
            let name = if actor.expressions.iter().any(|e| e.name == stem) {
                (2..)
                    .map(|i| format!("{stem} {i}"))
                    .find(|n| !actor.expressions.iter().any(|e| &e.name == n))
                    .unwrap()
            } else {
                stem.into()
            };
            actor.expressions.push(Expression { name, image: file });
            p.character = Some(id);
            return Ok(());
        }
        let sc = p.story.scene_mut(&scene).ok_or("Сцена удалена.")?;
        let at = index.unwrap_or(0);
        if let Some(ev) = sc.events.get_mut(at) {
            match (part, &mut ev.kind) {
                (Part::Voice, EventKind::Say { sound, .. }) => {
                    *sound = Some(file);
                    return Ok(());
                }
                (Part::Background, EventKind::Background { image, .. }) => {
                    *image = file;
                    return Ok(());
                }
                (Part::Music, EventKind::PlayMusic { track, .. }) => {
                    *track = file;
                    return Ok(());
                }
                (Part::Effect, EventKind::Sound { file: old, .. }) => {
                    *old = file;
                    return Ok(());
                }
                _ => (),
            }
        }
        let kind = match part {
            Part::Background => EventKind::Background {
                image: file,
                fade: 0.0,
            },
            Part::Music => EventKind::PlayMusic {
                track: file,
                volume: 0.5,
                fade: 0.0,
                looped: true,
            },
            Part::Effect => EventKind::Sound { file, volume: 1.0 },
            _ => unreachable!(),
        };
        let ev = Event::new(kind);
        p.event = Some(ev.id.clone());
        sc.events.insert(at, ev);
        return Ok(());
    }
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > 16 * 1024 * 1024 {
        return Err("Файл превышает 16 МиБ.".into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    match part {
        Part::Story => {
            let d = if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
            {
                let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Глава");
                let lines: Vec<_> = text
                    .trim_start_matches('﻿')
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| draft::DraftLine {
                        speaker: None,
                        text: s.into(),
                        thought: false,
                    })
                    .collect();
                if lines.is_empty() {
                    return Err("В истории нет текста.".into());
                }
                draft::Draft {
                    variables:vec![],
                    characters: vec![],
                    scenes: vec![draft::DraftScene {
                        source_ids: Default::default(),
                        backgrounds:vec![],
                        key: "start".into(),
                        name: name.into(),
                        chapter: None,
                        lines,
                        choices: vec![],
                        next: None,
                        ending: Some(name.into()),
                    }],
                }
            } else {
                draft::parse_draft(&text)?
            };
            draft::validate_rules(&d,&p.story)?;
            let added = if p.story.scenes.len() == 1 && p.story.scenes[0].events.is_empty() {
                draft::apply_draft(&mut p.story, &d)
            } else {
                draft::attach_branch(&mut p.story, &scene, &d.scenes[0].name, &d)?
            };
            p.select(added.first().cloned(), None);
        }
        Part::Variables => {
            let vars: Vec<VarDef> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let mut names: std::collections::BTreeSet<_> =
                p.story.variables.iter().map(|v| v.name.as_str()).collect();
            for v in &vars {
                if v.name.trim().is_empty() || !names.insert(&v.name) {
                    return Err(format!("Пустое или повторное имя переменной «{}».", v.name));
                }
            }
            p.story.variables.extend(vars);
        }
        Part::Interface => {
            #[derive(serde::Deserialize)]
            struct Panel {
                pos: DialogPos,
            }
            let panel: Panel = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let ev = Event::new(EventKind::DialogBox { pos: panel.pos });
            p.event = Some(ev.id.clone());
            p.story
                .scene_mut(&scene)
                .unwrap()
                .events
                .insert(index.unwrap_or(0), ev);
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_story_sprite_and_background_into_playable_entities() {
        let tmp = tempfile::tempdir().unwrap();
        vn_store::project::create(tmp.path(), "Маяк").unwrap();
        let mut p = Project::open(tmp.path()).unwrap();
        let input = tmp.path().join("chapter.json");
        std::fs::write(&input,r#"{"scenes":[{"key":"a","name":"Маяк","lines":[{"speaker":"Лена","text":"Свет!"}],"ending":"Дом"}]}"#).unwrap();
        apply(&mut p, Part::Story, &input).unwrap();
        let scene = p.scene.clone().unwrap();
        p.character = Some(p.story.characters[0].id.clone());
        let img = tmp.path().join("Лена.png");
        std::fs::write(&img, include_bytes!("../../vn-store/tests/media/frame.png")).unwrap();
        apply(&mut p, Part::Sprite, &img).unwrap();
        apply(&mut p, Part::Background, &img).unwrap();
        assert_eq!(p.story.characters[0].expressions.len(), 1);
        assert!(matches!(
            p.story.scene(&scene).unwrap().events[0].kind,
            EventKind::Background { .. }
        ));
        let say = p.story.scene(&scene).unwrap().events[1].id.clone();
        p.select(Some(scene.clone()), Some(say));
        let audio = tmp.path().join("реплика.mp3");
        std::fs::write(
            &audio,
            include_bytes!("../../vn-store/tests/media/tone.mp3"),
        )
        .unwrap();
        apply(&mut p, Part::Voice, &audio).unwrap();
        assert!(
            matches!(&p.story.scene(&scene).unwrap().events[1].kind,EventKind::Say{sound:Some(path),..} if p.files.contains(path))
        );
        apply(&mut p, Part::Music, &audio).unwrap();
        apply(&mut p, Part::Effect, &audio).unwrap();
        std::fs::write(&input, r#"[{"name":"свет","initial":true}]"#).unwrap();
        apply(&mut p, Part::Variables, &input).unwrap();
        std::fs::write(&input, r#"{"pos":"top"}"#).unwrap();
        apply(&mut p, Part::Interface, &input).unwrap();
        let chapter = tmp.path().join("Продолжение.txt");
        std::fs::write(&chapter, "Рассвело.").unwrap();
        apply(&mut p, Part::Story, &chapter).unwrap();
        assert_eq!(p.story.scenes.len(), 2);
        p.save().unwrap();
        assert_eq!(project::load(tmp.path()).unwrap().story, p.story);
        let prior = p.story.clone();
        std::fs::write(&input, "{}").unwrap();
        assert!(apply(&mut p, Part::Story, &input).is_err());
        assert_eq!(prior, p.story);
    }
}
