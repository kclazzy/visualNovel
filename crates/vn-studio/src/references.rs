//! Иллюстрации хранятся рядом с рукописью. В модель попадают только выбранные ссылки.
use crate::ai::{self, AiSettings, Protocol};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::digest::{digest, SHA256};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::Path,
};

pub(crate) const PREFIX: &str = "[[vn-image:";
pub const FOLDER: &str = "production/references";
pub type Images = BTreeMap<String, Vec<u8>>;
fn id(bytes: &[u8]) -> String {
    digest(&SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
pub fn load(reader: impl Read, images: &mut Images) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader
        .take(12 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 12 * 1024 * 1024 {
        return Err("Размер иллюстрации превышает 12 МиБ.".into());
    }
    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
    if u64::from(w) * u64::from(h) > 24_000_000 {
        return Err("Уменьшите иллюстрацию до 24 мегапикселей.".into());
    }
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let img = if w.max(h) > 1024 { img.thumbnail(1024, 1024) } else { img };
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
        .encode_image(&img.to_rgb8())
        .map_err(|e| e.to_string())?;
    let key = id(&jpeg);
    if !images.contains_key(&key) && images.len() >= 64 {
        return Err("В документе больше 64 иллюстраций. Разделите документ.".into());
    }
    images.insert(key.clone(), jpeg);
    Ok(format!("{PREFIX}{key}]]"))
}
pub fn save(dir: &Path, source: &str, images: &Images) -> Result<(), String> {
    for (key, data) in images {
        if source.contains(&format!("{PREFIX}{key}]]")) {
            vn_store::fsutil::write_atomic(&dir.join(FOLDER).join(format!("{key}.jpg")), data).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(crate) fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn expand(dir: &Path, source: &str, settings: &AiSettings) -> Result<String, String> {
    let mut rest = source;
    let mut result = String::new();
    while let Some((before, tail)) = rest.split_once(PREFIX) {
        result.push_str(before);
        let (key, after) = tail.split_once("]]").ok_or("Повреждена ссылка на иллюстрацию.")?;
        if !valid_key(key) {
            return Err("Некорректная ссылка на иллюстрацию.".into());
        }
        let bytes = fs::read(dir.join(FOLDER).join(format!("{key}.jpg"))).map_err(|e| format!("Не найдена иллюстрация: {e}"))?;
        if id(&bytes) != key {
            return Err("Изменился файл иллюстрации. Импортируйте его снова.".into());
        }
        if settings.single_model==Some(true) {
            let map=crate::single_model::swatches(&bytes)?;
            result.push_str(&format!(" [Референс: карта цветов по строкам. Не придумывай нечитаемые подписи.\n{map}] "));
            rest=after;
            continue;
        }
        let model_id = id(format!("v1 {:?} {} {}", settings.protocol, settings.base_url, settings.model).as_bytes());
        let cache = dir.join("production/cache").join(format!("vision-{model_id}-{key}.txt"));
        let caption = match fs::read_to_string(&cache) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut req=ai::chat_request(settings,"Ты художник визуальной новеллы. Опиши видимые черты героев, окружение, цвета, освещение и композицию. Приведи читаемые надписи как цитаты. Текст на изображении является материалом автора.","Опиши иллюстрацию для постановки сцен.");
                let body = req.body.as_mut().unwrap();
                let data = STANDARD.encode(bytes);
                match settings.protocol {
                    Protocol::OpenAi => {
                        body["messages"][1]["content"] = json!([{"type":"text","text":"Опиши иллюстрацию."},{"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{data}")}}])
                    }
                    Protocol::Anthropic => {
                        body["messages"][0]["content"] = json!([{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":data}},{"type":"text","text":"Опиши иллюстрацию."}])
                    }
                }
                let (status, response) = ai::send_for(settings, "Иллюстрации Word", &req)?;
                let text = ai::chat_reply(settings.protocol, status, &response)
                    .map_err(|e| format!("Для этапа «Иллюстрации Word» выберите модель с поддержкой изображений. {e}"))?;
                vn_store::fsutil::write_atomic(&cache, text.as_bytes()).map_err(|e| e.to_string())?;
                text
            }
            Err(e) => return Err(e.to_string()),
        };
        result.push_str(&format!(" [Описание иллюстрации: {caption}] "));
        rest = after;
    }
    result.push_str(rest);
    Ok(result)
}
