//! Источники ресурсов и кэш текстур с фоновой загрузкой.
use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Откуда игра берёт файлы: папка проекта (редактор) или пакет `.vnpak` (игра).
pub trait Assets: Send + Sync {
    fn read(&self, path: &str) -> Option<Vec<u8>>;
}

pub struct DirAssets(pub PathBuf);

impl Assets for DirAssets {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(path)).ok()
    }
}

pub struct PackAssets(pub vn_store::pack::Pack);

impl Assets for PackAssets {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.asset(path)
    }
}

/// Крупные изображения уменьшаются до этого размера по большей стороне.
const MAX_SIDE: u32 = 2560;
/// Текстура, не нужная столько секунд, выгружается из памяти.
const KEEP_SECONDS: f64 = 90.0;

fn decode(bytes: &[u8], max_side: u32) -> Option<ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode().ok()?;
    if img.width().max(img.height()) > max_side {
        img = img.resize(max_side, max_side, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

enum Slot {
    Loading,
    Missing,
    Ready(TextureHandle, f64),
}

/// Кэш текстур. Файлы читаются и декодируются в фоновом потоке, окно при этом не замирает.
pub struct Textures {
    requests: Sender<(String, u32, Context)>,
    slots: HashMap<String, Slot>,
    rx: Receiver<(String, Option<ColorImage>)>,
}

impl Textures {
    pub fn new(assets: Arc<dyn Assets>) -> Self {
        let (requests, jobs) = channel::<(String, u32, Context)>();
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        std::thread::spawn(move || {
            for (name, max_side, ctx) in jobs {
                let image = assets.read(&name).and_then(|bytes| decode(&bytes, max_side));
                if tx.send((name, image)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            requests,
            slots: HashMap::new(),
            rx,
        }
    }

    /// Текстура по пути ресурса; `None`, пока она грузится или если файла нет.
    pub fn get(&mut self, ctx: &Context, path: &str) -> Option<TextureHandle> {
        while let Ok((name, image)) = self.rx.try_recv() {
            let slot = match image {
                Some(img) => Slot::Ready(ctx.load_texture(&name, img, TextureOptions::LINEAR), 0.0),
                None => Slot::Missing,
            };
            self.slots.insert(name, slot);
        }
        if path.is_empty() {
            return None;
        }
        let now = ctx.input(|i| i.time);
        match self.slots.get_mut(path) {
            Some(Slot::Ready(tex, used)) => {
                *used = now;
                Some(tex.clone())
            }
            Some(_) => None,
            None => {
                self.slots.insert(path.to_string(), Slot::Loading);
                let max_side = ctx.input(|i| i.max_texture_side).clamp(1, MAX_SIDE as usize) as u32;
                let _ = self.requests.send((path.to_owned(), max_side, ctx.clone()));
                None
            }
        }
    }

    /// Все ли перечисленные изображения уже загружены (или отсутствуют).
    pub fn settled(&self, paths: &[&str]) -> bool {
        paths
            .iter()
            .all(|p| p.is_empty() || matches!(self.slots.get(*p), Some(Slot::Ready(..) | Slot::Missing)))
    }

    /// Выгрузить давно не использованные текстуры.
    pub fn collect_garbage(&mut self, now: f64) {
        self.slots
            .retain(|_, s| !matches!(s, Slot::Ready(_, used) if now - *used > KEEP_SECONDS));
    }

    /// Забыть файл (его заменили на диске) или все файлы сразу.
    pub fn forget(&mut self, path: Option<&str>) {
        match path {
            Some(p) => drop(self.slots.remove(p)),
            None => self.slots.clear(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_background_respects_the_device_texture_limit() {
        let image = decode(include_bytes!("../../vn-store/tests/media/red.png"), 8).unwrap();
        assert_eq!(image.size, [8, 8]);
    }
}
