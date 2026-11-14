use crate::{
    Result,
    picture::{Picture, decode_picture},
    progress::progress,
};
use std::{
    fs::File,
    io::{self, Write},
    time::{SystemTime, UNIX_EPOCH},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn add(zip: &mut ZipWriter<&mut File>, name: &str, content: &str) -> Result<()> {
    zip.start_file(
        name,
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    )?;
    zip.write_all(content.as_bytes())?;
    Ok(())
}

pub fn package(file: &mut File, title: &str, pictures: &[Picture], rtl: bool) -> Result<()> {
    let mut zip = ZipWriter::new(file);
    add(&mut zip, "mimetype", "application/epub+zip")?;
    add(
        &mut zip,
        "META-INF/container.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    )?;
    let title = escape(title);
    let mut manifest = String::from(
        r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#,
    );
    let mut spine = String::new();
    let mut toc = String::new();
    progress("生成", 0, pictures.len());
    for (index, picture) in pictures.iter().enumerate() {
        let n = index + 1;
        let image_name = format!("images/{n}.{}", picture.extension);
        let cover = if index == 0 {
            " properties=\"cover-image\""
        } else {
            ""
        };
        manifest.push_str(&format!(r#"<item id="image{n}" href="{image_name}" media-type="{}"{cover}/><item id="page{n}" href="pages/{n}.xhtml" media-type="application/xhtml+xml"/>"#, picture.media_type));
        spine.push_str(&format!(
            r#"<itemref idref="page{n}" properties="rendition:spread-none"/>"#
        ));
        toc.push_str(&format!(
            r#"<li><a href="pages/{n}.xhtml">第 {n} 页</a></li>"#
        ));
        // Wide/square images stay intact, centered on a portrait 2:3 page.
        let (w, h) = (
            picture.width,
            if picture.width >= picture.height {
                picture
                    .width
                    .saturating_add(picture.width / 2 + picture.width % 2)
            } else {
                picture.height
            },
        );
        add(
            &mut zip,
            &format!("EPUB/pages/{n}.xhtml"),
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" lang="zh" xml:lang="zh"><head><title>第 {n} 页</title><meta name="viewport" content="width={w}, height={h}"/><style>html,body{{margin:0;padding:0;width:{w}px;height:{h}px;}}img{{display:block;width:{w}px;height:{h}px;object-fit:contain;}}</style></head><body><img src="../{image_name}" alt="第 {n} 页"/></body></html>"#
            ),
        )?;
        zip.start_file(
            format!("EPUB/{image_name}"),
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        if picture.convert_png {
            // Decode one page at a time rather than retaining the whole book in memory.
            let (decoded, _) = decode_picture(&picture.path)?;
            decoded.write_with_encoder(image::codecs::png::PngEncoder::new(&mut zip))?;
        } else {
            io::copy(&mut File::open(&picture.path)?, &mut zip)?;
        }
        progress("生成", n, pictures.len());
    }
    add(
        &mut zip,
        "EPUB/nav.xhtml",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="zh" xml:lang="zh"><head><title>{title}</title></head><body><nav epub:type="toc"><h1>目录</h1><ol>{toc}</ol></nav><nav epub:type="landmarks"><h2>阅读起点</h2><ol><li><a epub:type="bodymatter" href="pages/1.xhtml">正文</a></li></ol></nav></body></html>"#
        ),
    )?;
    let identifier = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let modified = time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)?
        .format(&time::format_description::well_known::Rfc3339)?;
    let direction = if rtl { "rtl" } else { "ltr" };
    add(
        &mut zip,
        "EPUB/package.opf",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id" prefix="rendition: http://www.idpf.org/vocab/rendition/#"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book-id">urn:bookforge:{identifier}</dc:identifier><dc:title>{title}</dc:title><dc:language>zh</dc:language><meta property="dcterms:modified">{modified}</meta><meta property="rendition:layout">pre-paginated</meta><meta property="rendition:spread">none</meta></metadata><manifest>{manifest}</manifest><spine page-progression-direction="{direction}">{spine}</spine></package>"#
        ),
    )?;
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_xml() {
        assert_eq!(escape("A&B<\"'>"), "A&amp;B&lt;&quot;&apos;&gt;");
    }
}
