use std::{
    fs::File,
    io::{Cursor, Read, Write},
    ops::Range,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageReader, Limits, codecs::jpeg::JpegEncoder,
    imageops::FilterType,
};
use roxmltree::{Document, Node};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::survey::Form;

const TEMPLATE: &[u8] = include_bytes!("../template.docx");
const DOCUMENT_XML: &str = "word/document.xml";
const PORTRAIT: &str = "word/media/image1.jpeg";
const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELATIVE_FIELDS: [&str; 5] = ["rel", "name", "birth", "job", "address"];

type Edit = (Range<usize>, String);

pub fn build_docx(form: &Form, photo: Option<&[u8]>, output: &Path) -> Result<()> {
    let mut template = ZipArchive::new(Cursor::new(TEMPLATE))?;
    let mut xml = String::new();
    template.by_name(DOCUMENT_XML)?.read_to_string(&mut xml)?;
    let rendered = render_xml(&xml, form)?;
    let photo = photo.map(prepare_photo).transpose()?;

    let mut result = ZipWriter::new(File::create(output)?);
    let xml_options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for index in 0..template.len() {
        let item = template.by_index(index)?;
        match (item.name(), &photo) {
            (DOCUMENT_XML, _) => {
                result.start_file(DOCUMENT_XML, xml_options)?;
                result.write_all(rendered.as_bytes())?;
            }
            (PORTRAIT, Some(jpeg)) => {
                result.start_file(
                    PORTRAIT,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                )?;
                result.write_all(jpeg)?;
            }
            _ => result.raw_copy_file(item)?,
        }
    }
    result.finish()?;
    Ok(())
}

fn render_xml(xml: &str, form: &Form) -> Result<String> {
    let doc = Document::parse(xml).context("parse Obyektivka document XML")?;
    let text_nodes = || doc.descendants().filter(|n| n.has_tag_name((WORD_NS, "t")));
    let work = text_nodes()
        .find(|n| n.text() == Some("{{work}}"))
        .and_then(|n| n.ancestors().find(|p| p.has_tag_name((WORD_NS, "p"))))
        .context("missing work paragraph in template")?;
    let relative = text_nodes()
        .find(|n| n.text() == Some("{{rel}}"))
        .and_then(|n| n.ancestors().find(|p| p.has_tag_name((WORD_NS, "tr"))))
        .context("missing relative row in template")?;
    let work_spacing = work
        .descendants()
        .find(|n| n.has_tag_name((WORD_NS, "spacing")))
        .and_then(|n| n.attribute_node((WORD_NS, "after")))
        .context("missing work paragraph spacing in template")?;

    let mut edits = Vec::new();
    for node in text_nodes().filter(|n| !n.ancestors().any(|p| p == work || p == relative)) {
        if let Some(template_text) = node.text().filter(|text| text.contains("{{")) {
            let filled = fill(template_text, |key| match (key, form.values.get(key)) {
                ("fio", Some(value)) => value.to_uppercase(),
                ("phone", Some(value)) => value.clone(),
                (_, Some(value)) if value.is_empty() => "Yo‘q".into(),
                (_, Some(value)) => value.clone(),
                _ => String::new(),
            });
            edits.push((node.range(), word_text(&filled)));
        }
    }

    let mut lines = form
        .work
        .iter()
        .map(String::as_str)
        .filter(|line| !line.trim().is_empty())
        .peekable();
    let mut work_xml = String::new();
    if lines.peek().is_none() {
        work_xml.push_str(&render_fragment(
            xml,
            work,
            "work",
            |_| "Yo’q",
            Some((work_spacing.range_value(), "240")),
        ));
    } else {
        while let Some(line) = lines.next() {
            let spacing = if lines.peek().is_none() { "240" } else { "80" };
            work_xml.push_str(&render_fragment(
                xml,
                work,
                "work",
                |_| line,
                Some((work_spacing.range_value(), spacing)),
            ));
        }
    }
    edits.push((work.range(), work_xml));

    let mut rows = String::new();
    for values in &form.relatives {
        rows.push_str(&render_fragment(
            xml,
            relative,
            "",
            |key| {
                RELATIVE_FIELDS
                    .iter()
                    .position(|&field| field == key)
                    .map_or("", |index| values[index].as_str())
            },
            None,
        ));
    }
    edits.push((relative.range(), rows));
    Ok(apply_edits(xml, 0..xml.len(), edits))
}

fn render_fragment<'a>(
    xml: &str,
    fragment: Node<'_, '_>,
    key_filter: &str,
    get: impl Fn(&str) -> &'a str,
    spacing: Option<(Range<usize>, &str)>,
) -> String {
    let mut edits = Vec::new();
    for node in fragment
        .descendants()
        .filter(|n| n.has_tag_name((WORD_NS, "t")))
    {
        if let Some(key) = node
            .text()
            .and_then(|s| s.strip_prefix("{{"))
            .and_then(|s| s.strip_suffix("}}"))
            && (key_filter.is_empty() || key == key_filter)
        {
            edits.push((node.range(), word_text(get(key))));
        }
    }
    if let Some((range, value)) = spacing {
        edits.push((range, value.into()));
    }
    apply_edits(xml, fragment.range(), edits)
}

fn apply_edits(xml: &str, range: Range<usize>, mut edits: Vec<Edit>) -> String {
    edits.sort_unstable_by_key(|(range, _)| range.start);
    let mut result = String::with_capacity(range.len());
    let mut cursor = range.start;
    for (range, replacement) in edits {
        result.push_str(&xml[cursor..range.start]);
        result.push_str(&replacement);
        cursor = range.end;
    }
    result.push_str(&xml[cursor..range.end]);
    result
}

fn fill(mut text: &str, value: impl Fn(&str) -> String) -> String {
    let mut result = String::with_capacity(text.len());
    while let Some((before, field)) = text.split_once("{{") {
        let Some((key, after)) = field.split_once("}}") else {
            break;
        };
        result.push_str(before);
        result.push_str(&value(key));
        text = after;
    }
    result.push_str(text);
    result
}

fn word_text(value: &str) -> String {
    const START: &str = "<w:t xml:space=\"preserve\">";
    let mut escaped = String::with_capacity(value.len() + 32);
    escaped.push_str(START);
    for ch in value.replace("\r\n", "\n").chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\n' | '\r' => {
                escaped.push_str("</w:t><w:br/>");
                escaped.push_str(START);
            }
            '\t' => {
                escaped.push_str("</w:t><w:tab/>");
                escaped.push_str(START);
            }
            '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => {
                escaped.push(ch)
            }
            _ => {}
        }
    }
    escaped.push_str("</w:t>");
    escaped
}

fn prepare_photo(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().context("read portrait format")?;
    let (width, height) = decoder.dimensions();
    ensure!(
        u64::from(width) * u64::from(height) <= 16_000_000,
        "portrait pixel count exceeds limit"
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);

    const WIDTH: u32 = 600;
    const HEIGHT: u32 = 600 * 1094740 / 892810;
    let (width, height) = image.dimensions();
    let ratio = f64::from(WIDTH) / f64::from(HEIGHT);
    let crop_width = (f64::from(height) * ratio)
        .round()
        .clamp(1.0, f64::from(width)) as u32;
    let crop_height = (f64::from(width) / ratio)
        .round()
        .clamp(1.0, f64::from(height)) as u32;
    let left = (width - crop_width) / 2;
    let top = (f64::from(height - crop_height) * 0.35).round() as u32;
    let cropped = image
        .crop_imm(left, top, crop_width, crop_height)
        .into_rgb8();
    let resized = image::imageops::resize(&cropped, WIDTH, HEIGHT, FilterType::Lanczos3);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 92).encode_image(&resized)?;
    Ok(jpeg)
}
