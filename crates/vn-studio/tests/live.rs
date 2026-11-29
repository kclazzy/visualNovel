//! Приёмка на реальных моделях. Запускается явно, тарифицируется провайдерами.
use vn_studio::{
    ai::{AiSettings, PRESETS},
    production::{self, Brief, Providers},
    routes,
};

#[test]
#[ignore = "Платные запросы к выбранному текстовому сервису и OpenAI Media"]
fn manuscript_to_playable_web_game() -> Result<(), String> {
    let setting = |name: &str| std::env::var(name).map_err(|_| format!("Укажите {name}"));
    let name = setting("VN_TEXT_PROVIDER")?;
    let preset = PRESETS
        .iter()
        .position(|p| p.name == name)
        .ok_or("Нет такого текстового провайдера")?;
    let mut text_ai = AiSettings::default();
    text_ai.use_preset(preset);
    text_ai.api_key = setting("VN_TEXT_KEY")?;
    text_ai.model = setting("VN_TEXT_MODEL")?;
    let model = text_ai.model.clone();
    let brief = Brief {
        source: "Короткая история на русском. Вера у маяка выбирает спрятать ключ или отдать его рыбаку. Одна реплика Веры на каждом пути, два разных финала.".into(),
        ..Default::default()
    };
    let cloud = Providers {
        text_ai,
        media: brief.media.clone(),
        media_key: setting("VN_MEDIA_KEY")?,
        ambience_key: String::new(),
        paused: Default::default(),
    };
    let project = tempfile::tempdir().map_err(|e| e.to_string())?;
    let dir = project.path();
    let initial = vn_store::project::create(dir, "Ключ маяка")?;
    let story = production::produce(dir, initial, &brief, &model, &cloud, &mut |stage| eprintln!("{stage}"))?;
    let paths = routes::explore(&story, None)?;
    assert!(
        paths
            .paths
            .iter()
            .map(|r| &r.end_event)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            >= 2
    );
    assert!(!story.characters.is_empty());
    let assets = story.assets_used();
    assert!(assets.iter().any(|p| p.ends_with(".mp3")));
    assert!(assets.iter().any(|p| p.starts_with("assets/characters/")));
    assert!(assets.iter().any(|p| p.starts_with("assets/backgrounds/")));
    let web = vn_store::export::export_web(dir, &story)?;
    assert!(web.join("index.html").is_file() && web.with_extension("zip").is_file());
    Ok(())
}
