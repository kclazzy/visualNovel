//! The chat model authors artwork as bounded paint instructions. Only pixels enter the game.
use crate::{
    ai::{self, AiSettings},
    production::Media,
};
use image::{ImageFormat, Rgba, RgbaImage};
use serde::Deserialize;
use std::{
    io::{Cursor, Write},
    process::{Command, Stdio},
};

#[derive(Deserialize)]
struct Drawing {
    base: String,
    shapes: Vec<Shape>,
}
#[derive(Deserialize)]
struct Shape {
    kind: Primitive,
    #[serde(rename = "box")]
    bounds: [u8; 4],
    color: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Primitive {
    Rect,
    Ellipse,
}
fn color(s: &str) -> Result<Rgba<u8>, String> {
    let hex = s.trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Недопустимый цвет {s}"));
    }
    let n = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
    Ok(Rgba([(n >> 16) as u8, (n >> 8) as u8, n as u8, 255]))
}

// A compact colour map preserves the composition of a reference for text-only endpoints.
pub(crate) fn swatches(bytes: &[u8]) -> Result<String, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| e.to_string())?
        .thumbnail(12, 12)
        .to_rgba8();
    Ok(img
        .rows()
        .map(|row| {
            row.map(|p| {
                if p[3] < 64 {
                    "------".into()
                } else {
                    format!("{:02x}{:02x}{:02x}", p[0], p[1], p[2])
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn render(reply: &str, portrait: bool) -> Result<Vec<u8>, String> {
    let start = reply.find('{').ok_or("В ответе отсутствует рисунок JSON")?;
    let end = reply
        .rfind('}')
        .filter(|i| *i >= start)
        .ok_or("Рисунок JSON оборван")?;
    let drawing: Drawing = serde_json::from_str(&reply[start..=end]).map_err(|e| e.to_string())?;
    if drawing.shapes.is_empty() || drawing.shapes.len() > 256 {
        return Err("Требуется от 1 до 256 фигур".into());
    }
    let (w, h) = if portrait { (384, 576) } else { (768, 432) };
    let mut canvas = RgbaImage::from_pixel(
        w,
        h,
        if portrait {
            Rgba([0, 0, 0, 0])
        } else {
            color(&drawing.base)?
        },
    );
    for shape in drawing.shapes {
        let [x, y, r, b] = shape.bounds;
        if r > 100 || b > 100 || x >= r || y >= b {
            return Err("Границы фигур должны возрастать в диапазоне 0–100".into());
        }
        let ink = color(&shape.color)?;
        let (left, top, right, bottom) = (
            x as u32 * w / 100,
            y as u32 * h / 100,
            r as u32 * w / 100,
            b as u32 * h / 100,
        );
        for py in top..bottom {
            for px in left..right {
                if matches!(shape.kind, Primitive::Ellipse) {
                    let dx = (2 * px + 1) as f32 - (left + right) as f32;
                    let dy = (2 * py + 1) as f32 - (top + bottom) as f32;
                    if (dx / (right - left) as f32).powi(2) + (dy / (bottom - top) as f32).powi(2)
                        > 1.0
                    {
                        continue;
                    }
                }
                canvas.put_pixel(px, py, ink);
            }
        }
    }
    let mut out = Cursor::new(Vec::new());
    canvas
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

pub(crate) fn paint(
    settings: &AiSettings,
    kind: Media,
    prompt: &str,
    reference: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let portrait = kind == Media::Portrait;
    let subject = if portrait {
        "Герой на прозрачном холсте 2:3. Нарисуй одежду, лицо, волосы и позу."
    } else {
        "Пейзаж 16:9. Создай передний и дальний планы."
    };
    let mut task = format!("{subject}\n{prompt}");
    if let Some(image) = reference {
        task.push_str(&format!(
            "\nПалитра и композиция эталона по строкам:\n{}",
            swatches(image)?
        ));
    }
    let system = r##"Ты рисуешь иллюстрацию в стиле геометрической графики. Возвращай только JSON: {"base":"#112233","shapes":[{"kind":"rect","box":[10,20,60,80],"color":"#ffeedd"}]}. Используй 12–48 упорядоченных фигур для выразительной композиции. kind: rect или ellipse; box: целые проценты [лево,верх,право,низ] от 0 до 100. Рисуй от заднего слоя к переднему."##;
    let first = ai::ask(settings, system, &task)?;
    match render(&first, portrait) {
        Ok(png) => Ok(png),
        Err(problem) => render(
            &ai::ask(
                settings,
                system,
                &format!("{task}\nИсправь формат рисунка: {problem}"),
            )?,
            portrait,
        )
        .map_err(|e| format!("Модель не сформировала рисунок: {e}")),
    }
}

#[cfg(not(windows))]
fn command() -> Option<Command> {
    ["espeak-ng", "espeak"]
        .into_iter()
        .find(|bin| {
            Command::new(bin)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })
        .map(Command::new)
}
#[cfg(windows)]
fn command() -> Option<Command> {
    Some(Command::new("powershell.exe"))
}

pub(crate) fn speech_available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| command().is_some())
}
pub(crate) fn speech(text: &str) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file = dir.path().join("voice.wav");
    let mut cmd = command().ok_or("Для системной речи установите espeak-ng.")?;
    #[cfg(windows)]
    {
        let source = dir.path().join("line.json");
        let latin = phonetic_russian(text);
        std::fs::write(
            &source,
            serde_json::json!({"text":text,"latin":latin}).to_string(),
        )
        .map_err(|e| e.to_string())?;
        cmd.args(["-NoProfile","-NonInteractive","-Command",r#"
            $ErrorActionPreference='Stop'
            Add-Type -AssemblyName System.Speech
            $s=New-Object System.Speech.Synthesis.SpeechSynthesizer
            $data=[IO.File]::ReadAllText($env:VN_VOICE_TEXT) | ConvertFrom-Json
            $line=$data.text
            if ($line -match '[\u0400-\u04ff]') {
                $v=$s.GetInstalledVoices() | Where-Object { $_.Enabled -and $_.VoiceInfo.Culture.TwoLetterISOLanguageName -eq 'ru' } | Select-Object -First 1
                if ($v) { $s.SelectVoice($v.VoiceInfo.Name) } else { $line=$data.latin }
            }
            $s.SetOutputToWaveFile($env:VN_VOICE_FILE)
            $s.Speak([string]$line)
            $s.SetOutputToNull()
            $s.Dispose()
        "#]).env("VN_VOICE_FILE",&file).env("VN_VOICE_TEXT",&source);
    }
    #[cfg(not(windows))]
    cmd.args([
        "--stdin",
        "-b",
        "1",
        "-v",
        if text.chars().any(|c| ('А'..='я').contains(&c)) {
            "ru"
        } else {
            "en"
        },
        "-w",
    ])
    .arg(&file);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    #[cfg(not(windows))]
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    let result = child.wait_with_output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "Системный синтез речи: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    std::fs::read(file).map_err(|e| e.to_string())
}

#[cfg(any(windows, test))]
fn phonetic_russian(text: &str) -> String {
    const LETTERS: [&str; 32] = [
        "a", "b", "v", "g", "d", "ye", "zh", "z", "ee", "y", "k", "l", "m", "n", "o", "p", "r",
        "s", "t", "u", "f", "kh", "ts", "ch", "sh", "shch", "", "y", "", "e", "yu", "ya",
    ];
    let mut out = String::new();
    for letter in text.chars() {
        match letter.to_lowercase().next().unwrap_or(letter) {
            c @ 'а'..='я' => out.push_str(LETTERS[(c as u32 - 'а' as u32) as usize]),
            'ё' => out.push_str("yo"),
            _ => out.push(letter),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_russian_voice_can_read_the_same_line_phonetically() {
        assert_eq!(
            super::phonetic_russian("Свет! Ёж у маяка."),
            "svyet! yozh u mayaka."
        );
    }
}
