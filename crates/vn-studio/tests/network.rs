//! Сетевые части редактора против настоящего HTTP-сервера на этом же компьютере:
//! запрос действительно уходит по сети, ответ действительно разбирается.
mod support;
use std::{net::TcpListener, io::Write};
use support::serve;
use vn_studio::ai::{self, AiSettings};
use vn_studio::update::{self, Check};

fn local_ai(base: &str, preset: usize, key: &str) -> AiSettings {
    let mut s = AiSettings::default();
    s.use_preset(preset);
    s.base_url = format!("{base}/v1");
    s.api_key = key.into();
    s.model = "test-model".into();
    s
}

#[test]
fn local_ai_server_is_asked_and_its_story_becomes_a_draft() {
    let story = r#"{"scenes":[{"key":"a","name":"Причал","lines":[{"text":"Туман."}],"ending":"Конец"}]}"#;
    let reply = serde_json::json!({"choices": [{"message": {"role": "assistant", "content": story}}]});
    let models = serde_json::json!({"object": "list", "data": [{"id": "qwen"}, {"id": "llama"}]});
    let (base, seen) = serve(vec![("/v1/chat/completions", 200, reply.to_string().into_bytes()), ("/v1/models", 200, models.to_string().into_bytes())]);
    let settings = local_ai(&base, 0, "");
    assert_eq!(ai::list_models(&settings).unwrap(), vec!["llama", "qwen"]);
    let text = ai::ask(&settings, "system rules", "история про маяк").unwrap();
    let draft = vn_core::draft::parse_draft(&text).unwrap();
    assert_eq!(draft.scenes[0].name, "Причал");
    let seen = seen.lock().unwrap();
    let (request, headers, body) = &seen[1];
    assert_eq!(request, "POST /v1/chat/completions HTTP/1.1");
    assert!(!headers.to_lowercase().contains("authorization"), "локальному ИИ ключ не отправляется");
    let sent: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!((sent["model"].as_str(), sent["messages"][1]["content"].as_str()), (Some("test-model"), Some("история про маяк")));
}

#[test]
fn cloud_ai_gets_the_key_and_its_refusal_is_explained() {
    let reply = serde_json::json!({"content": [{"type": "text", "text": "{\"scenes\":[]}"}]});
    let (base, seen) = serve(vec![("/v1/messages", 200, reply.to_string().into_bytes())]);
    assert_eq!(ai::ask(&local_ai(&base, 4, "secret-key"), "s", "u").unwrap(), "{\"scenes\":[]}");
    let headers = seen.lock().unwrap()[0].1.to_lowercase();
    assert!(headers.contains("x-api-key: secret-key") && headers.contains("anthropic-version:"), "{headers}");

    let (base, _) = serve(vec![("/v1/chat/completions", 401, br#"{"error":{"message":"Incorrect API key: leaked-token"}}"#.to_vec())]);
    let e = ai::ask(&local_ai(&base, 2, "bad"), "s", "u").unwrap_err();
    assert!(e.contains("401") && e.contains("OpenAI") && e.contains("test-model") && !e.contains("leaked-token") && e.contains("ключ"), "{e}");
}

#[test]
fn ai_that_is_not_running_gives_a_helpful_message() {
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let e = ai::list_models(&local_ai(&format!("http://{free}"), 0, "")).unwrap_err();
    assert!(e.contains("Не удалось связаться") && e.contains("запущена"), "{e}");
}

fn zip_with(name: &str, text: &str) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    w.write_all(text.as_bytes()).unwrap();
    w.finish().unwrap().into_inner()
}

#[test]
fn update_button_finds_a_newer_release_downloads_and_installs_it() {
    let latest = format!("/repos/{}/releases/latest", update::REPO);
    let latest: &'static str = Box::leak(latest.into_boxed_str());
    // Адрес архива известен только после запуска сервера, поэтому серверов два: API и файлы.
    let (files, _) = serve(vec![("/download.zip", 200, zip_with("vn-studio.exe", "version 99"))]);
    let release = serde_json::json!({"tag_name": "v99.0.0", "body": "Новое", "html_url": "https://example.test", "assets": [{"name": format!("vn-studio-v99.0.0-{}", update::ASSET_SUFFIX), "browser_download_url": format!("{files}/download.zip")}]});
    let (api, seen) = serve(vec![(latest, 200, release.to_string().into_bytes())]);
    let Check::Available(found) = update::check_at(&api).unwrap() else { panic!("выпуск 99 новее установленного") };
    assert!(seen.lock().unwrap()[0].1.to_lowercase().contains("user-agent: vn-studio"), "GitHub отклоняет запросы без User-Agent");
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("vn-studio.exe"), "version 0").unwrap();
    update::install_to(&found, tmp.path()).unwrap();
    assert_eq!(std::fs::read_to_string(tmp.path().join("vn-studio.exe")).unwrap(), "version 99");
    assert_eq!(std::fs::read_to_string(tmp.path().join("vn-studio.exe.old")).unwrap(), "version 0");
}

#[test]
fn update_button_handles_no_releases_same_version_and_broken_download() {
    let latest: &'static str = Box::leak(format!("/repos/{}/releases/latest", update::REPO).into_boxed_str());
    let (api, _) = serve(vec![]);
    assert!(update::check_at(&api).unwrap_err().contains("нет опубликованных выпусков"));
    let same = serde_json::json!({"tag_name": format!("v{}", update::CURRENT), "assets": []});
    let (api, _) = serve(vec![(latest, 200, same.to_string().into_bytes())]);
    assert_eq!(update::check_at(&api).unwrap(), Check::UpToDate);
    let (files, _) = serve(vec![("/bad.zip", 200, b"oops".to_vec())]);
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("vn-studio.exe"), "version 0").unwrap();
    let broken = update::Release { tag: "v9".into(), notes: String::new(), page: String::new(), asset: Some(format!("{files}/bad.zip")) };
    assert!(update::install_to(&broken, tmp.path()).unwrap_err().contains("повреждён"));
    let missing = update::Release { asset: Some(format!("{files}/none.zip")), ..broken };
    assert!(update::install_to(&missing, tmp.path()).unwrap_err().contains("404"));
    assert_eq!(std::fs::read_to_string(tmp.path().join("vn-studio.exe")).unwrap(), "version 0", "неудачное обновление ничего не портит");
}

#[test]
fn switching_clouds_isolates_keys_and_keeps_assigned_models() {
    let mut s=AiSettings::default();
    s.use_preset(4);
    s.api_key="claude-key".into();s.model="reviewer".into();
    s.assign_role("audit");
    s.use_preset(6);
    assert!(s.api_key.is_empty());
    s.api_key="deep-key".into();s.model="writer".into();
    assert_eq!(s.for_role("audit").api_key,"claude-key");
    assert_eq!(s.for_role("script").api_key,"deep-key");
    s.use_preset(4);
    assert_eq!(s.api_key,"claude-key");
    assert_eq!(s.model,"reviewer");
}

#[test]
fn additional_providers_support_catalog_chat_and_roles() {
    for (name, url) in [
        ("xAI (Grok)", "https://api.x.ai/v1"),
        ("Together AI", "https://api.together.xyz/v1"),
        ("Fireworks AI", "https://api.fireworks.ai/inference/v1"),
        ("Qwen (Model Studio)", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1"),
    ] {
        let index = ai::PRESETS.iter().position(|p| p.name == name).expect(name);
        let mut s = AiSettings::default();
        s.use_preset(index);
        assert_eq!(s.base_url, url);
        let (base, seen) = serve(vec![
            ("/v1/models", 200, br#"{"data":[{"id":"test-model"}]}"#.to_vec()),
            ("/v1/chat/completions", 200, br#"{"choices":[{"message":{"content":"ok"}}]}"#.to_vec()),
        ]);
        s = local_ai(&base, index, "test-key");
        s.assign_role("audit");
        s.use_preset(0);
        let role = s.for_role("audit");
        assert_eq!(ai::list_models(&role).unwrap(), ["test-model"]);
        assert_eq!(ai::ask(&role, "canon", "scene").unwrap(), "ok");
        assert!(seen.lock().unwrap().iter().all(|(_, h, _)| h.to_lowercase().contains("authorization: bearer test-key")));
    }
}

#[test]
fn illustration_reaches_vision_model_as_pixels_and_caption_is_reused() {
    let (base,seen)=serve(vec![("/v1/chat/completions",200,br#"{"choices":[{"message":{"content":"Blue coat"}}]}"#.to_vec())]);
    let dir=tempfile::tempdir().unwrap();
    let mut images=vn_studio::references::Images::new();
    let marker=vn_studio::references::load(&include_bytes!("../../vn-store/tests/media/frame.png")[..],&mut images).unwrap();
    vn_studio::references::save(dir.path(),&marker,&images).unwrap();
    let settings=local_ai(&base,2,"test");
    let result=vn_studio::references::expand(dir.path(),&marker,&settings).unwrap();
    assert!(result.contains("Blue coat"));
    assert_eq!(result,vn_studio::references::expand(dir.path(),&marker,&settings).unwrap());
    let requests=seen.lock().unwrap();
    assert_eq!(requests.len(),1);
    assert!(requests[0].2.contains("data:image/jpeg;base64,"));
}

#[test]
fn a_single_text_connection_paints_a_scene_without_an_image_key() {
    use vn_studio::production::{Cloud,Media,Providers};
    let design=serde_json::json!({"scenes":[{"key":"s","name":"Маяк","lines":[{"speaker":"Вера","text":"Свет!"}],"ending":"Утро"}],"background":"Маяк","pause":0.2,"expression":"neutral","base":"#101020","shapes":[{"kind":"rect","box":[10,10,90,90],"color":"#ccaa00"}]});
    let answer=serde_json::json!({"choices":[{"message":{"content":design.to_string()}}]});
    let (base,seen)=serve(vec![("/v1/chat/completions",200,answer.to_string().into_bytes())]);
    let providers=Providers{text_ai:local_ai(&base,0,"").for_production("",""),media:Default::default(),media_key:String::new(),ambience_key:String::new(),paused:Default::default()};
    let png=providers.asset(Media::Background,"Маяк в сумерках").unwrap();
    let img=image::load_from_memory(&png).unwrap().into_rgba8();
    assert_eq!(img.get_pixel(img.width()/2,img.height()/2).0,[204,170,0,255]);
    assert_eq!(img.get_pixel(0,0).0,[16,16,32,255]);
    assert!(seen.lock().unwrap()[0].2.contains("Маяк в сумерках"));
    let tmp=tempfile::tempdir().unwrap();
    let project=vn_store::project::create(tmp.path(),"Утро").unwrap();
    let brief=vn_studio::production::Brief{source:"Вера идёт к маяку.".into(),..Default::default()};
    providers.check_models(&brief.media,&["plan","script","stage"],true).unwrap();
    let story=vn_studio::production::produce(tmp.path(),project,&brief,"test-model",&providers,&mut |_|{}).unwrap();
    let web=vn_store::export::export_web(tmp.path(),&story).unwrap();
    assert!(web.with_extension("zip").is_file());
    if providers.speech_enabled() {
        let voiced=story.scenes.iter().flat_map(|sc| &sc.events).find_map(|e| match &e.kind {
            vn_core::model::EventKind::Say {sound:Some(path),..} => Some(path), _ => None
        }).expect("Озвученная реплика");
        assert!(voiced.ends_with(".wav"));
        vn_store::media::read(&web,voiced).unwrap();
    }
    let portrait=&story.characters[0].expressions[0].image;
    assert_eq!(image::open(web.join(portrait)).unwrap().into_rgba8().get_pixel(0,0).0[3],0);
    assert!(seen.lock().unwrap().iter().all(|(url,_,body)|url.contains("/chat/completions") && body.contains("test-model")));
}
