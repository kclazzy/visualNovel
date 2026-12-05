use std::collections::BTreeSet;
use vn_core::{cond::Cond, model::*, runtime::Runtime};
use vn_studio::production::{plan_hints, readiness, Brief};

#[test]
fn an_explicitly_unfinished_background_requires_a_plan_hint() {
    let brief = Brief {
        source: "Обе сцены требуют фон старого маяка.".into(),
        plan: "Фоны: TODO".into(),
        ..Default::default()
    };
    let hints = plan_hints(&brief);
    assert!(hints.iter().any(|hint| hint.contains("Фоны")), "{hints:?}");
}

#[test]
fn scene_readiness_warns_when_one_playable_path_has_no_background() {
    let mut story = Story::new("Маяк");
    story.variables.push(VarDef {
        name: "свет".into(),
        initial: Value::Bool(false),
        description: String::new(),
    });
    let options: Vec<_> = [false, true]
        .into_iter()
        .map(|lit| {
            let mut option = ChoiceOption::new(
                if lit {
                    "Зажечь"
                } else {
                    "Оставить тёмным"
                },
                None,
            );
            option.effects.push(VarOp {
                var: "свет".into(),
                action: VarAction::Set,
                value: Value::Bool(lit),
            });
            option
        })
        .collect();
    let mut bg = Event::new(EventKind::Background {
        image: "assets/backgrounds/light.png".into(),
        fade: 0.0,
    });
    bg.background_when = Some(Cond::parse("свет == true").unwrap());
    story.scenes[0].events = vec![
        Event::new(EventKind::Choice {
            prompt: "Что сделать?".into(),
            options: options.clone(),
        }),
        bg,
        Event::new(EventKind::End {
            title: "Конец".into(),
        }),
    ];
    for (i, option) in options.iter().enumerate() {
        let mut player = Runtime::new(story.clone());
        assert!(player.choose(&option.id));
        assert_eq!(player.state.stage.background.is_some(), i == 1);
    }
    let files=BTreeSet::from(["assets/backgrounds/light.png".into()]);
    let report=vn_studio::frames::inspect(&story,&files);
    let frame=report.frames.iter().find(|f|f.label(&story).contains("Оставить тёмным")).unwrap();
    let rt=frame.replay(&story).unwrap();
    assert_eq!(rt.state.vars["свет"],Value::Bool(false));
    assert!(rt.state.stage.background.is_none());
    assert!(report.frames.iter().all(|f|!f.label(&story).contains("Зажечь")));
    let hints = readiness(
        &story,
        &BTreeSet::from(["assets/backgrounds/light.png".into()]),
    );
    assert!(
        hints.iter().any(|hint| hint.to_lowercase().contains("фон")),
        "{hints:?}"
    );
}

#[test]
fn inherited_background_and_deliberate_blackout_are_ready() {
    let mut s=Story::new("Переход");
    let mut next=Scene::new("Новая сцена");
    next.events.push(Event::new(EventKind::End{title:"Финал".into()}));
    s.scenes[0].events=vec![
        Event::new(EventKind::Background{image:"assets/backgrounds/a.png".into(),fade:0.0}),
        Event::new(EventKind::Goto{scene:next.id.clone()})
    ];
    s.scenes.push(next);
    let files=BTreeSet::from(["assets/backgrounds/a.png".into()]);
    assert!(vn_studio::frames::inspect(&s,&files).frames.is_empty());
    assert!(!vn_studio::frames::inspect(&s,&BTreeSet::new()).frames.is_empty());
    s.scenes[0].events[0]=Event::new(EventKind::Fade{out:true,duration:0.0});
    assert!(vn_studio::frames::inspect(&s,&BTreeSet::new()).frames.is_empty());
}
