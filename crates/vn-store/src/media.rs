//! Проверка ресурсов теми же кодеками, что используются при воспроизведении.
use std::{fs, io::Cursor, path::Path};
use symphonia::core::{
    codecs::DecoderOptions, errors::Error, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

pub fn read(dir: &Path, rel: &str) -> Result<Vec<u8>, String> {
    let path = Path::new(rel);
    if !path.starts_with("assets") || !path.components().all(|p| matches!(p, std::path::Component::Normal(_))) {
        return Err(format!("Недопустимый путь ресурса «{rel}»"));
    }
    let bytes = fs::read(dir.join(path)).map_err(|e| format!("Ресурс «{rel}» не прочитан: {e}"))?;
    validate(rel, &bytes)?;
    Ok(bytes)
}

pub fn validate(rel: &str, bytes: &[u8]) -> Result<(), String> {
    let ext = Path::new(rel)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let result = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" => {
            image::load_from_memory_with_format(bytes, image::ImageFormat::from_extension(&ext).unwrap())
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        "mp3" | "wav" | "ogg" => audio(&ext, bytes).map_err(|e| e.to_string()),
        _ => Err("неизвестный формат".into()),
    };
    result.map_err(|e| format!("Ресурс «{rel}» не воспроизводится: {e}"))
}

fn audio(ext: &str, bytes: &[u8]) -> Result<(), Error> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())?
        .format;
    let track = format.default_track().ok_or(Error::DecodeError("нет звуковой дорожки"))?;
    let id = track.id;
    let mut codec = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;
    let mut heard = false;
    loop {
        match format.next_packet() {
            Ok(packet) if packet.track_id() == id => heard |= codec.decode(&packet)?.frames() > 0,
            Ok(_) => (),
            Err(Error::IoError(e)) if heard && e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}
