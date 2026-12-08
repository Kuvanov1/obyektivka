use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use obyektivka::document::build_docx;
use obyektivka::survey::Form;
use zip::ZipArchive;

const DOCUMENT: &str = "word/document.xml";
const PHOTO: &str = "word/media/image1.jpeg";
const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package_entries<R: Read + std::io::Seek>(archive: &mut ZipArchive<R>) -> BTreeSet<String> {
    (0..archive.len())
        .map(|index| archive.by_index(index).unwrap().name().to_owned())
        .collect()
}

fn read_entry<R: Read + std::io::Seek>(archive: &mut ZipArchive<R>, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

fn word_text(node: roxmltree::Node<'_, '_>) -> String {
    node.descendants()
        .filter(|child| child.has_tag_name((WORD_NS, "t")))
        .filter_map(|child| child.text())
        .collect()
}

fn fixture_form() -> Form {
    let mut form = Form::default();
    form.values.insert("fio", "Namuna & <Ism> Ota".into());
    form.values.insert("birth_place", "A & <B> {{fio}}".into());
    form.values.insert("party", String::new());
    form.values.insert("phone", "+998 90-123-45-67".into());
    form.work = vec![
        "First Company & {{fio}}".into(),
        " ".into(),
        "Second Position <Lead>".into(),
    ];
    form.relatives = vec![
        [
            "Otasi",
            "Sample Father",
            "1970",
            "Teacher {{job}}",
            "Sample Street",
        ]
        .map(String::from),
        ["Onasi", "Sample Mother", "1975", "Engineer", "Next Street"].map(String::from),
    ];
    form
}

fn fixture_photo() -> Vec<u8> {
    let image = RgbImage::from_pixel(100, 150, Rgb([50, 125, 200]));
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

#[test]
fn rendered_docx_preserves_layout_and_user_content() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("personal.docx");
    build_docx(&fixture_form(), Some(&fixture_photo()), &output).unwrap();

    let mut actual = ZipArchive::new(File::open(output).unwrap()).unwrap();
    let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("template.docx");
    let mut original = ZipArchive::new(File::open(template).unwrap()).unwrap();
    let entries = package_entries(&mut original);
    assert_eq!(package_entries(&mut actual), entries);
    for entry in entries {
        if entry != DOCUMENT && entry != PHOTO {
            assert_eq!(
                read_entry(&mut actual, &entry),
                read_entry(&mut original, &entry),
                "{entry}"
            );
        }
    }

    let xml = String::from_utf8(read_entry(&mut actual, DOCUMENT)).unwrap();
    let document = roxmltree::Document::parse(&xml).unwrap();
    let paragraphs: Vec<_> = document
        .descendants()
        .filter(|node| node.has_tag_name((WORD_NS, "p")))
        .collect();
    let paragraph_texts: Vec<String> = paragraphs.iter().copied().map(word_text).collect();
    for value in [
        "NAMUNA & <ISM> OTA",
        "A & <B> {{fio}}",
        "+998 90-123-45-67",
        "Yo‘q",
    ] {
        assert!(
            paragraph_texts.iter().any(|text| text.contains(value)),
            "missing {value}"
        );
    }

    let work: Vec<_> = paragraphs
        .iter()
        .copied()
        .zip(&paragraph_texts)
        .filter(|(_, text)| {
            text.starts_with("First Company") || text.starts_with("Second Position")
        })
        .map(|(paragraph, content)| {
            let spacing = paragraph
                .descendants()
                .find(|node| node.has_tag_name((WORD_NS, "spacing")))
                .unwrap();
            (
                content.as_str(),
                spacing.attribute((WORD_NS, "after")).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        work,
        [
            ("First Company & {{fio}}", "80"),
            ("Second Position <Lead>", "240"),
        ]
    );

    let rows: Vec<_> = document
        .descendants()
        .filter(|node| node.has_tag_name((WORD_NS, "tr")))
        .collect();
    assert_eq!(rows.len(), 3);
    for (row, relative) in rows[1..].iter().zip(&fixture_form().relatives) {
        let cells: Vec<_> = row
            .children()
            .filter(|node| node.has_tag_name((WORD_NS, "tc")))
            .map(word_text)
            .collect();
        assert_eq!(&cells, relative);
    }
    let placeholder_count = xml.matches("{{").count();
    assert_eq!(placeholder_count, 3, "unexpected unexpanded placeholders");

    let jpeg = read_entry(&mut actual, PHOTO);
    let pixels = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg)
        .unwrap()
        .to_rgb8();
    assert_eq!(pixels.dimensions(), (600, 735));
    let distance: u16 = pixels
        .get_pixel(10, 10)
        .0
        .into_iter()
        .zip([50, 125, 200])
        .map(|(actual, expected)| u16::from(actual.abs_diff(expected)))
        .sum();
    assert!(distance < 8, "unexpected photo color {distance}");
}

#[test]
fn portrait_applies_jpeg_orientation_before_cropping() {
    let image = RgbImage::from_fn(100, 150, |x, _| {
        if x < 50 {
            Rgb([240, 10, 10])
        } else {
            Rgb([10, 10, 240])
        }
    });
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut buffer, ImageFormat::Jpeg)
        .unwrap();
    let mut jpeg = buffer.into_inner();
    // EXIF orientation 6 means a clockwise quarter turn.
    let exif = b"\xff\xe1\x00\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    jpeg.splice(2..2, exif.iter().copied());

    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("portrait.docx");
    build_docx(&fixture_form(), Some(&jpeg), &output).unwrap();
    let mut archive = ZipArchive::new(File::open(output).unwrap()).unwrap();
    let photo = read_entry(&mut archive, PHOTO);
    let photo = image::load_from_memory(&photo).unwrap().to_rgb8();
    assert!(photo.get_pixel(300, 100)[0] > 220);
    assert!(photo.get_pixel(300, 630)[2] > 220);
}

#[test]
fn empty_work_and_relatives_follow_the_template_fallback() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("minimal.docx");
    build_docx(&Form::default(), None, &output).unwrap();

    let mut actual = ZipArchive::new(File::open(output).unwrap()).unwrap();
    let template = Path::new(env!("CARGO_MANIFEST_DIR")).join("template.docx");
    let mut original = ZipArchive::new(File::open(template).unwrap()).unwrap();
    assert_eq!(
        read_entry(&mut actual, PHOTO),
        read_entry(&mut original, PHOTO)
    );
    let xml = String::from_utf8(read_entry(&mut actual, DOCUMENT)).unwrap();
    assert!(xml.contains("Yo’q"));
    assert_eq!(xml.matches("</w:tr>").count(), 1);
    assert!(!xml.contains("{{"));
}

#[test]
fn survey_can_finish_without_work_or_relatives() {
    use obyektivka::survey::{Action, Keyboard, Session};

    let mut session = Session::new();
    assert!(
        Session::first_messages()
            .iter()
            .any(|reply| reply.text.contains("1/16"))
    );
    for _ in 0..16 {
        session.input(Some("answer"), None);
    }
    let Action::Reply(work) = session.input(None, Some("photo-file")) else {
        panic!("expected work prompt after the photo");
    };
    assert!(matches!(
        work.last().unwrap().keyboard,
        Keyboard::Buttons(["Ish tajribam yo‘q"])
    ));

    let Action::Reply(relatives) = session.input(Some("Ish tajribam yo‘q"), None) else {
        panic!("expected a choice to skip relatives");
    };
    assert!(relatives.iter().any(|reply| {
        matches!(reply.keyboard, Keyboard::Buttons(buttons) if buttons.contains(&"Qarindosh kiritmaslik"))
    }));

    let Action::Reply(ready) = session.input(Some("Qarindosh kiritmaslik"), None) else {
        panic!("expected the document confirmation after skipping relatives");
    };
    assert!(matches!(
        ready.last().unwrap().keyboard,
        Keyboard::Buttons(["Yana qo‘shish", "Tayyor"])
    ));
    assert!(matches!(
        session.input(Some("Tayyor"), None),
        Action::Generate
    ));
    assert!(session.form.work.is_empty());
    assert!(session.form.relatives.is_empty());
}

#[test]
fn survey_keeps_separate_forms_and_completes_both_relative_entries() {
    use obyektivka::survey::{Action, Keyboard, Reply, Session};

    fn replies(action: Action) -> Vec<Reply> {
        match action {
            Action::Reply(replies) => replies,
            _ => panic!("expected a survey reply"),
        }
    }

    let mut session = Session::new();
    let mut other = Session::new();
    let values = [
        ("fio", "NAMUNA ISM OTA"),
        ("birth_date", "01.01.2000"),
        ("birth_place", "Toshkent"),
        ("nationality", "O'zbek"),
        ("party", "Yo‘q"),
        ("education", "Oliy"),
        ("university", "Namuna universiteti"),
        ("speciality", "Dasturchi"),
        ("license", "B"),
        ("degree", "Yo‘q"),
        ("title", "Yo‘q"),
        ("languages", "Ingliz tili"),
        ("military", "Yo‘q"),
        ("awards", "Yo‘q"),
        ("deputy", "Yo‘q"),
        ("phone", "+998 90-123-45-67"),
    ];
    assert!(matches!(
        session.input(None, Some("not-yet")),
        Action::Ignore
    ));
    for (index, (_, value)) in values.iter().enumerate() {
        let answer = format!("  {value}  ");
        let messages = replies(session.input(Some(&answer), None));
        assert_eq!(messages.len(), 1);
        if index + 1 < values.len() {
            assert!(messages[0].text.contains(&format!("{}/16", index + 2)));
        }
        if index == 3 {
            assert!(matches!(messages[0].keyboard, Keyboard::Buttons(["Yo‘q"])));
        }
        if index == 15 {
            assert!(messages[0].text.contains("3x4"));
        }
    }
    assert_eq!(
        session.form.values,
        values
            .into_iter()
            .map(|(key, value)| (key, value.into()))
            .collect(),
    );
    assert!(other.form.values.is_empty());

    let messages = replies(session.input(Some("not-a-photo"), None));
    assert!(messages[0].text.contains("rasm"));
    let messages = replies(session.input(None, Some("photo-file")));
    assert!(messages[0].html);
    assert!(matches!(
        messages[0].keyboard,
        Keyboard::Buttons(["Ish tajribam yo‘q"])
    ));
    assert_eq!(session.photo_id.as_deref(), Some("photo-file"));
    assert!(other.photo_id.is_none());

    let messages = replies(session.input(Some("Tugatish"), None));
    assert!(matches!(
        messages[0].keyboard,
        Keyboard::Buttons(["Ish tajribam yo‘q"])
    ));
    for value in [" First Company ", "Second Position"] {
        let messages = replies(session.input(Some(value), None));
        assert!(messages[0].text.contains("Qo‘shildi"));
        assert!(matches!(
            messages[0].keyboard,
            Keyboard::Buttons(["Tugatish"])
        ));
    }
    assert_eq!(session.form.work, ["First Company", "Second Position"]);
    let first_relative = replies(session.input(Some("Tugatish"), None));
    assert!(first_relative.last().unwrap().text.contains("1/5"));

    let relatives = [
        ["Otasi", "Sample Father", "1970", "Teacher", "Sample Street"],
        ["Onasi", "Sample Mother", "1975", "Engineer", "Next Street"],
    ];
    for (index, relative) in relatives.iter().enumerate() {
        for (field, value) in relative.iter().enumerate() {
            let messages = replies(session.input(Some(value), None));
            assert_eq!(messages.len(), 1);
            if field < 4 {
                assert!(messages[0].text.contains(&format!("{}/5", field + 2)));
            }
        }
        if index == 0 {
            let messages = replies(session.input(Some("invalid"), None));
            assert!(messages[0].text.contains("Tugmalardan"));
            let second_relative = replies(session.input(Some("Yana qo‘shish"), None));
            assert!(second_relative[0].text.contains("1/5"));
        }
    }
    assert_eq!(
        session.form.relatives,
        relatives.map(|relative| relative.map(String::from))
    );
    assert!(matches!(
        session.input(Some("Tayyor"), None),
        Action::Generate
    ));
    assert!(!session.word_sent);
    session.word_sent = true;
    assert!(matches!(
        session.input(Some("Tayyor"), None),
        Action::Generate
    ));
    assert!(session.word_sent);
    assert_eq!(replies(session.input(Some("Yana qo‘shish"), None)).len(), 1);
    assert!(!session.word_sent);
    assert!(other.form.relatives.is_empty());
    assert!(matches!(
        other.input(Some("Tayyor"), None),
        Action::Reply(_)
    ));
}

#[tokio::test]
#[ignore = "requires LibreOffice and pdftotext"]
async fn generated_docx_converts_to_readable_pdf() {
    use std::process::Command;

    let directory = tempfile::tempdir().unwrap();
    let docx = directory.path().join("personal.docx");
    build_docx(&fixture_form(), Some(&fixture_photo()), &docx).unwrap();
    let pdf = obyektivka::pdf::convert(&docx).await.unwrap();
    assert_eq!(pdf, docx.with_extension("pdf"));
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));

    let output = Command::new("pdftotext")
        .arg(pdf)
        .arg("-")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    for expected in [
        "NAMUNA & <ISM> OTA",
        "First Company & {{fio}}",
        "Second Position <Lead>",
        "Sample Father",
        "Sample Mother",
    ] {
        assert!(text.contains(expected), "missing {expected} in {text}");
    }
}

#[test]
fn survey_rejects_excess_input_without_losing_answers_or_blocking_completion() {
    use obyektivka::survey::{Action, Session};

    let mut session = Session::new();
    let oversized = "Ж".repeat(2049);
    let Action::Reply(messages) = session.input(Some(&oversized), None) else {
        panic!("expected an answer length error");
    };
    assert!(messages[0].text.contains("4096"));
    assert!(session.form.values.is_empty());

    let boundary = "Ж".repeat(2048);
    session.input(Some(&boundary), None);
    assert_eq!(session.form.values["fio"], boundary);
    for _ in 0..15 {
        session.input(Some("answer"), None);
    }
    session.input(None, Some("photo-file"));
    for _ in 0..100 {
        session.input(Some("company"), None);
    }
    let Action::Reply(messages) = session.input(Some("excess company"), None) else {
        panic!("expected a work entry limit reply");
    };
    assert!(messages[0].text.contains("100"));
    assert_eq!(session.form.work.len(), 100);
    session.input(Some("Tugatish"), None);

    let long_label = "Ж".repeat(140);
    for index in 0..100 {
        session.input(Some(&long_label), None);
        for _ in 0..3 {
            session.input(Some("relative detail"), None);
        }
        let Action::Reply(messages) = session.input(Some("relative address"), None) else {
            panic!("expected relative confirmation");
        };
        assert!(messages[0].text.contains('…'));
        assert!(messages[0].text.chars().count() < 200);
        if index < 99 {
            session.input(Some("Yana qo‘shish"), None);
        }
    }
    let Action::Reply(messages) = session.input(Some("Yana qo‘shish"), None) else {
        panic!("expected a relative limit reply");
    };
    assert!(messages[0].text.contains("100"));
    assert_eq!(session.form.relatives.len(), 100);
    assert_eq!(session.form.relatives[99][0], long_label);
    assert!(matches!(
        session.input(Some("Tayyor"), None),
        Action::Generate
    ));
}

#[test]
fn survey_preserves_existing_entries_at_section_byte_limits() {
    use obyektivka::survey::{Action, Session};

    let mut session = Session::new();
    for _ in 0..16 {
        session.input(Some("answer"), None);
    }
    session.input(None, Some("photo-file"));
    let full_answer = "Ж".repeat(2048);
    for _ in 0..8 {
        session.input(Some(&full_answer), None);
    }
    let Action::Reply(messages) = session.input(Some("excess company"), None) else {
        panic!("expected a work size limit reply");
    };
    assert!(messages[0].text.contains("hajm chegarasiga"));
    assert_eq!(session.form.work.len(), 8);
    session.input(Some("Tugatish"), None);

    for index in 0..3 {
        for _ in 0..5 {
            session.input(Some(&full_answer), None);
        }
        if index < 2 {
            session.input(Some("Yana qo‘shish"), None);
        }
    }
    let Action::Reply(messages) = session.input(Some("Yana qo‘shish"), None) else {
        panic!("expected a relative size limit reply");
    };
    assert!(messages[0].text.contains("hajm chegarasiga"));
    assert_eq!(session.form.relatives.len(), 3);
    assert!(matches!(
        session.input(Some("Tayyor"), None),
        Action::Generate
    ));
}
