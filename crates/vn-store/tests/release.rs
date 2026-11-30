use vn_core::model::*;
use vn_store::{export, project};
#[test]
fn a_broken_asset_cannot_replace_a_playable_release() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut s = project::create(dir, "Игра").unwrap();
    let asset = "assets/backgrounds/test.png";
    std::fs::write(dir.join(asset), include_bytes!("media/frame.png")).unwrap();
    s.scenes[0].events = vec![
        Event::new(EventKind::Background {
            image: asset.into(),
            fade: 0.,
        }),
        Event::new(EventKind::End {
            title: "Конец".into()
        }),
    ];
    let out = export::export_web(dir, &s).unwrap();
    let archive = out.with_extension("zip");
    let first = std::fs::read(&archive).unwrap();
    std::fs::write(dir.join(asset), b"broken").unwrap();
    assert!(export::export_web(dir, &s).is_err());
    assert!(out.join("index.html").is_file());
    assert_eq!(std::fs::read(archive).unwrap(), first);
}

#[test]
fn archive_install_failure_restores_previous_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let story = project::create(tmp.path(), "Книга").unwrap();
    let web = export::export_web(tmp.path(), &story).unwrap();
    let before = std::fs::read(web.join("sw.js")).unwrap();
    let zip = web.with_extension("zip");
    std::fs::rename(&zip, tmp.path().join("first.zip")).unwrap();
    std::fs::create_dir(&zip).unwrap();
    assert!(export::export_web(tmp.path(), &story).is_err());
    assert_eq!(std::fs::read(web.join("sw.js")).unwrap(), before);
    std::fs::remove_dir(zip).unwrap();
    assert!(export::export_web(tmp.path(), &story).is_ok());
}

#[test]
fn broken_audio_names_the_file_that_needs_replacing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut story = project::create(tmp.path(), "Звук").unwrap();
    let rel = "assets/sounds/voice.mp3";
    story.scenes[0].events.push(Event::new(EventKind::Sound {
        file: rel.into(),
        volume: 1.0,
    }));
    std::fs::write(tmp.path().join(rel), include_bytes!("media/tone.mp3")).unwrap();
    export::export_web(tmp.path(), &story).unwrap();
    std::fs::write(tmp.path().join(rel), b"ID3 corrupt").unwrap();
    assert!(export::export_web(tmp.path(), &story).unwrap_err().contains(rel));
}

#[test]
fn manually_imported_corrupt_background_leaves_the_project_usable() {
    let tmp=tempfile::tempdir().unwrap();
    let dir=tmp.path();
    let story=project::create(dir,"Фон").unwrap();
    let src=dir.join("manual.png");
    std::fs::write(&src,b"broken").unwrap();
    assert!(project::import_asset(dir,project::AssetKind::Background,&src).is_err());
    assert!(project::list_assets(dir).is_empty());
    std::fs::write(&src,include_bytes!("media/frame.png")).unwrap();
    assert!(project::import_asset(dir,project::AssetKind::Background,&src).is_ok());
    assert!(export::export_web(dir,&story).is_ok());
}
