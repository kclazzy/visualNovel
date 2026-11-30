//! Открытые критерии продуктовой приёмки. Запуск отдельно от регрессии:
//! cargo test -p vn-studio --test goal_acceptance -- --ignored
use std::collections::BTreeSet;
use vn_core::{cond::Cond, model::*, runtime::Runtime};
use vn_studio::production::{plan_hints, readiness, Brief};

#[test]
#[ignore = "Открытый критерий: задание на фон ещё не написано"]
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
#[ignore = "Открытый критерий: фон необходим на обоих путях"]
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
    let hints = readiness(
        &story,
        &BTreeSet::from(["assets/backgrounds/light.png".into()]),
    );
    assert!(
        hints.iter().any(|hint| hint.to_lowercase().contains("фон")),
        "{hints:?}"
    );
}
