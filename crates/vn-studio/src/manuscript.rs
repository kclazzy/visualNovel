//! Локальный импорт материала автора. Файл превращается в редактируемый текст.
use crate::references::{self, Images};
use roxmltree::Node;
use std::collections::BTreeMap;
use std::{fs::File, io::Read, path::Path};
const MAX_TEXT: u64 = 8 * 1024 * 1024;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

fn word(node: Node<'_, '_>, tag: &str) -> bool {
    node.is_element() && node.tag_name().name() == tag && matches!(node.tag_name().namespace(), Some(W | STRICT))
}
fn attr<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    node.attribute((node.tag_name().namespace()?, key))
}
fn paragraph(node: Node<'_, '_>, references: &BTreeMap<String, String>) -> String {
    let mut text = String::new();
    for child in node.descendants().filter(Node::is_element) {
        if child.tag_name().name() == "blip" {
            if let Some(marker) = child
                .attributes()
                .find(|a| a.name() == "embed")
                .and_then(|a| references.get(a.value()))
            {
                text.push_str(marker);
            }
        } else if word(child, "t") {
            text.push_str(child.text().unwrap_or_default());
        } else if word(child, "tab") {
            text.push('\t');
        } else if word(child, "br") || word(child, "cr") {
            text.push('\n');
        }
    }
    let style = node
        .descendants()
        .find(|n| word(*n, "pStyle"))
        .and_then(|n| attr(n, "val"))
        .unwrap_or("");
    let heading = style
        .strip_prefix("Heading")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|n| (1..=6).contains(n));
    if let Some(level) = heading {
        format!("{} {text}", "#".repeat(level))
    } else if style == "ListBullet" {
        format!("- {text}")
    } else if style == "ListNumber" {
        format!("1. {text}")
    } else {
        text
    }
}

fn docx(file: File, images: &mut Images) -> Result<String, String> {
    if file.metadata().map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024 {
        return Err("Файл DOCX превышает 64 МиБ. Сохраните копию без крупных иллюстраций.".into());
    }
    let mut archive = zip::ZipArchive::new(file).map_err(|_| "Не удалось открыть документ Word (.docx).")?;
    let entry = archive
        .by_name("word/document.xml")
        .map_err(|_| "В DOCX отсутствует основной текст.")?;
    let xml = read_text(entry)?;
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            nodes_limit: 500_000,
            ..Default::default()
        },
    )
    .map_err(|e| format!("Ошибка чтения DOCX: {e}"))?;
    let body = doc
        .root_element()
        .children()
        .find(|n| word(*n, "body"))
        .ok_or("В DOCX отсутствует основной текст.")?;
    let mut references = BTreeMap::new();
    let embedded: std::collections::BTreeSet<_> = body
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "blip")
        .filter_map(|n| n.attributes().find(|a| a.name() == "embed").map(|a| a.value()))
        .collect();
    if !embedded.is_empty() {
        let rels = read_text(
            archive
                .by_name("word/_rels/document.xml.rels")
                .map_err(|_| "В DOCX отсутствуют связи иллюстраций.")?,
        )?;
        let rels = roxmltree::Document::parse(&rels).map_err(|e| e.to_string())?;
        for rel in rels.root_element().children().filter(Node::is_element) {
            let key = rel.attribute("Id").unwrap_or("");
            if !embedded.contains(key) || rel.attribute("TargetMode") == Some("External") {
                continue;
            }
            let path = rel.attribute("Target").unwrap_or("");
            let member = if path.starts_with("/word/") {
                path.trim_start_matches('/').to_owned()
            } else {
                format!("word/{path}")
            };
            let file = archive
                .by_name(&member)
                .map_err(|_| format!("В DOCX отсутствует изображение {member}"))?;
            let marker = references::load(file, images).map_err(|e| format!("Иллюстрация {member}: {e}"))?;
            references.insert(key.to_string(), marker);
        }
    }
    let mut lines = Vec::new();
    for node in body.descendants().filter(Node::is_element) {
        if word(node, "p") && !node.ancestors().any(|p| word(p, "tc")) {
            lines.push(paragraph(node, &references));
        } else if word(node, "tr") {
            let cells: Vec<_> = node
                .children()
                .filter(|n| word(*n, "tc"))
                .map(|cell| {
                    cell.descendants()
                        .filter(|n| word(*n, "p") && n.ancestors().find(|p| word(*p, "tc")) == Some(cell))
                        .map(|p| paragraph(p, &references))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            lines.push(cells.join(" | "));
        }
    }
    Ok(lines.join("\n"))
}

fn read_text(reader: impl Read) -> Result<String, String> {
    let mut bytes = Vec::new();
    reader.take(MAX_TEXT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_TEXT {
        return Err("Текст превышает 8 МиБ. Разделите документ на части.".into());
    }
    String::from_utf8(bytes).map_err(|_| "Сохраните текст в UTF-8 или в формате DOCX.".into())
}

pub struct Material {
    images: Images,
    name: String,
    sections: Vec<Section>,
}
struct Section {
    level: usize,
    title: String,
    text: String,
    selected: bool,
}

impl Material {
    pub fn read(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let mut images = Images::new();
        let text = match ext.as_str() {
            "docx" => docx(file, &mut images)?,
            "png" | "jpg" | "jpeg" | "webp" => references::load(file, &mut images)?,
            "txt" | "md" => read_text(file)?,
            _ => return Err("Поддерживаются DOCX, TXT и Markdown (.md).".into()),
        };
        let text = text.trim_start_matches('\u{feff}');
        if text.trim().is_empty() {
            return Err("В документе нет текста для импорта.".into());
        }
        let mut sections = Vec::new();
        let mut current = Section {
            level: 0,
            title: "Начало документа".into(),
            text: String::new(),
            selected: true,
        };
        let mut fence: Option<(char, usize)> = None;
        for line in text.lines() {
            let trimmed = line.trim_start();
            let heading = trimmed.trim_start_matches('#');
            let level = trimmed.len() - heading.len();
            if fence.is_none() && (1..=6).contains(&level) && heading.starts_with(' ') {
                if !current.text.is_empty() {
                    sections.push(current);
                }
                current = Section {
                    level,
                    title: heading.trim().into(),
                    text: String::new(),
                    selected: true,
                };
            }
            if let Some(c @ ('`' | '~')) = trimmed.chars().next() {
                let n = trimmed.chars().take_while(|ch| *ch == c).count();
                if n >= 3 {
                    match fence {
                        None => fence = Some((c, n)),
                        Some((a, b)) if a == c && n >= b && trimmed[n..].trim().is_empty() => fence = None,
                        _ => (),
                    }
                }
            }
            current.text.push_str(line);
            current.text.push('\n');
        }
        sections.push(current);
        Ok(Self {
            images,
            name: path.file_name().unwrap_or_default().to_string_lossy().into(),
            sections,
        })
    }
    pub fn selected(&self) -> String {
        self.sections.iter().filter(|s| s.selected).map(|s| s.text.as_str()).collect()
    }
}

#[derive(Default)]
pub struct Importer {
    pending: Option<Material>,
    error: Option<String>,
}
impl Importer {
    pub(crate) fn source_ui(&mut self, ui: &mut egui::Ui, p: &mut crate::app::Project) {
        ui.label("Рукопись или идея");
        crate::widgets::manuscript_field(ui, "source", &mut p.brief.source, 5, "Опишите жанр, место, героев и возможные финалы.");
        self.ui(ui, &mut p.brief.source, &p.dir);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, target: &mut String, dir: &Path) {
        if ui.button("Импортировать файл…").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Рукописи", &["docx", "txt", "md", "png", "jpg", "jpeg", "webp"])
                .pick_file()
            {
                match Material::read(&path) {
                    Ok(material) => {
                        self.pending = Some(material);
                        self.error = None;
                    }
                    Err(e) => {
                        self.error = Some(e);
                        self.pending = None;
                    }
                }
            }
        }
        if let Some(error) = &self.error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
        let Some(doc) = &mut self.pending else { return };
        ui.label(format!("{} · разделов: {}", doc.name, doc.sections.len()));
        ui.horizontal(|ui| {
            for (name, value) in [("Выбрать все", true), ("Снять выбор", false)] {
                if ui.button(name).clicked() {
                    for section in &mut doc.sections {
                        section.selected = value;
                    }
                }
            }
        });
        egui::ScrollArea::vertical().id_salt("sections").max_height(128.0).show_rows(
            ui,
            ui.spacing().interact_size.y,
            doc.sections.len(),
            |ui, rows| {
                for i in rows {
                    let section = &mut doc.sections[i];
                    let changed = ui
                        .horizontal(|ui| {
                            ui.add_space(section.level.saturating_sub(1) as f32 * 12.0);
                            ui.checkbox(&mut section.selected, &section.title)
                                .on_hover_ui(|ui| {
                                    ui.label(section.text.chars().take(350).collect::<String>());
                                })
                                .changed()
                        })
                        .inner;
                    if changed && section.level > 0 {
                        let (level, selected) = (section.level, section.selected);
                        for child in doc.sections[i + 1..].iter_mut().take_while(|s| s.level > level) {
                            child.selected = selected;
                        }
                    }
                }
            },
        );
        let mut close = false;
        let mut insert = None;
        ui.horizontal_wrapped(|ui| {
            let enabled = doc.sections.iter().any(|s| s.selected);
            if ui.add_enabled(enabled, egui::Button::new("Добавить в поле")).clicked() {
                insert = Some(false);
            }
            if !target.is_empty() && ui.add_enabled(enabled, egui::Button::new("Заменить текст поля")).clicked()
            {
                insert = Some(true);
            }
            close |= ui.button("Отмена").clicked();
        });
        if let Some(replace) = insert {
            let selected = doc.selected();
            match references::save(dir, &selected, &doc.images) {
                Ok(()) => {
                    if replace {
                        target.clear();
                    } else if !target.is_empty() {
                        target.push_str("\n\n");
                    }
                    target.push_str(&selected);
                    close = true;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if close {
            self.pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn word_sections_keep_runs_lists_and_table_rows_in_reading_order() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("story.DOCX");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(zip,r#"<w:document xmlns:w="{W}"><w:body>
          <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Замысел</w:t></w:r></w:p>
          <w:p><w:r><w:t>Первая </w:t></w:r><w:r><w:t>реплика &amp; ответ</w:t></w:r></w:p>
          <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Герои</w:t></w:r></w:p>
          <w:p><w:pPr><w:pStyle w:val="ListBullet"/></w:pPr><w:r><w:t>Вера</w:t></w:r></w:p>
          <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Имя</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Голос</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:body></w:document>"#).unwrap();
        zip.finish().unwrap();
        let mut doc = Material::read(&path).unwrap();
        assert_eq!(
            doc.selected(),
            "# Замысел\nПервая реплика & ответ\n## Герои\n- Вера\nИмя | Голос\n"
        );
        doc.sections[0].selected = false;
        assert_eq!(doc.selected(), "## Герои\n- Вера\nИмя | Голос\n");
    }

    #[test]
    fn markdown_headings_in_code_are_preserved_as_content() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("notes.md");
        std::fs::write(&path, "\u{feff}# Один\r\n```\r\n# пример\r\n```\r\n## Два\r\nА").unwrap();
        let doc = Material::read(&path).unwrap();
        assert_eq!(doc.sections.len(), 2);
        assert!(doc.selected().contains("# пример\n```\n## Два"));
    }

    #[test]
    fn author_appends_one_section_and_its_children_to_existing_notes() {
        use egui_kittest::{kittest::Queryable, Harness};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("notes.md");
        std::fs::write(&path, "# Мир\nгород\n# Герои\n## Вера\nврач").unwrap();
        let state = (
            Importer {
                pending: Some(Material::read(&path).unwrap()),
                error: None,
            },
            String::from("Замысел"),
        );
        let mut h = Harness::builder()
            .with_size(egui::vec2(700., 500.))
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, (picker, text): &mut (Importer, String)| picker.ui(ui, text, tmp.path()),
                state,
            );
        h.run();
        for label in ["Снять выбор", "Герои", "Добавить в поле"] {
            h.get_by_label(label).click();
            h.run();
        }
        assert_eq!(h.state().1, "Замысел\n\n# Герои\n## Вера\nврач\n");
    }

    #[test]
    fn excessive_xml_complexity_is_rejected_even_when_the_document_has_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("complex.docx");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        write!(
            zip,
            r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>Глава</w:t></w:r></w:p>{}</w:body></w:document>"#,
            "<x/>".repeat(500_000)
        )
        .unwrap();
        zip.finish().unwrap();
        assert!(Material::read(&path).is_err());
    }

    #[test]
    fn embedded_word_image_is_preserved_with_its_paragraph() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("illustrated.docx");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", options).unwrap();
        write!(zip,r#"<w:document xmlns:w="{W}" xmlns:a="urn:drawing" xmlns:r="urn:relations"><w:body><w:p><w:r><w:t>Пальто героя</w:t><w:drawing><a:blip r:embed="rId3"/></w:drawing></w:r></w:p></w:body></w:document>"#).unwrap();
        zip.start_file("word/_rels/document.xml.rels", options).unwrap();
        zip.write_all(br#"<Relationships><Relationship Id="rId3" Target="media/portrait.png"/></Relationships>"#)
            .unwrap();
        zip.start_file("word/media/portrait.png", options).unwrap();
        zip.write_all(include_bytes!("../../vn-store/tests/media/frame.png")).unwrap();
        zip.finish().unwrap();
        let material = Material::read(&path).unwrap();
        assert!(material.selected().starts_with("Пальто героя[[vn-image:"));
        let index = crate::coverage::Manuscript::read(&material.selected());
        assert_eq!(index.ids_in(&index.annotated).len(), 2);
        let mut vision = crate::ai::AiSettings::default();
        vision.single_model = Some(true);
        references::save(tmp.path(), &material.selected(), &material.images).unwrap();
        assert_eq!(std::fs::read_dir(tmp.path().join(references::FOLDER)).unwrap().count(), 1);
        let expanded = references::expand(tmp.path(), &index.annotated, &vision).unwrap();
        assert_eq!(index.ids_in(&expanded), index.ids_in(&index.annotated));
        assert!(expanded.contains("карта цветов"));
    }

    #[test]
    fn invalid_documents_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        for (name, bytes) in [("bad.docx", &b"broken"[..]), ("empty.txt", b"  "), ("wrong.txt", &[255][..])] {
            let path = tmp.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            assert!(Material::read(&path).is_err());
        }
    }
}
