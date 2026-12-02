use eframe::egui::{
    FontFamily, FontId, Stroke,
    text::{LayoutJob, TextFormat},
};
use scraper::{ElementRef, Html, Node};

use super::{INK, MUTED};

#[derive(Clone, Copy, Default)]
struct Style {
    size: Option<f32>,
    bold: bool,
    italic: bool,
    underline: bool,
    code: bool,
    preserve_space: bool,
}

impl Style {
    fn format(self) -> TextFormat {
        let color = if self.underline { MUTED } else { INK };
        TextFormat {
            font_id: FontId::new(
                self.size.unwrap_or(17.0),
                if self.code {
                    FontFamily::Monospace
                } else if self.bold {
                    FontFamily::Name("heading".into())
                } else {
                    FontFamily::Proportional
                },
            ),
            color,
            italics: self.italic,
            underline: if self.underline {
                Stroke::new(1.0_f32, color)
            } else {
                Stroke::NONE
            },
            ..Default::default()
        }
    }
}

pub(super) fn rich_html(source: &str) -> Vec<LayoutJob> {
    let html = Html::parse_fragment(source);
    let mut blocks = Vec::new();
    let mut current = LayoutJob::default();
    append(
        html.root_element(),
        Style::default(),
        &mut current,
        &mut blocks,
        0,
    );
    flush(&mut current, &mut blocks);
    blocks
}

fn flush(job: &mut LayoutJob, blocks: &mut Vec<LayoutJob>) {
    if !job.text.trim().is_empty() {
        blocks.push(std::mem::take(job));
    } else {
        *job = LayoutJob::default();
    }
}

fn append(
    element: ElementRef<'_>,
    mut style: Style,
    job: &mut LayoutJob,
    blocks: &mut Vec<LayoutJob>,
    depth: usize,
) {
    if depth >= 64 {
        return;
    }
    let tag = element.value().name();
    if matches!(
        tag,
        "script" | "style" | "template" | "iframe" | "object" | "head" | "noscript" | "svg"
    ) || element.attr("hidden").is_some()
    {
        return;
    }
    let block = matches!(
        tag,
        "p" | "div"
            | "section"
            | "article"
            | "blockquote"
            | "pre"
            | "tr"
            | "ul"
            | "ol"
            | "li"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    );
    if block {
        flush(job, blocks);
    }
    match tag {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            style.bold = true;
            style.size = Some(match tag {
                "h1" => 28.0,
                "h2" => 24.0,
                "h3" => 21.0,
                _ => 18.0,
            });
        }
        "b" | "strong" | "th" => style.bold = true,
        "i" | "em" | "blockquote" => style.italic = true,
        "u" | "a" => style.underline = true,
        "pre" => {
            style.code = true;
            style.preserve_space = true;
        }
        "code" => style.code = true,
        "br" => job.append("\n", 0.0, style.format()),
        "li" => {
            let prefix = if element
                .parent()
                .and_then(ElementRef::wrap)
                .is_some_and(|parent| parent.value().name() == "ol")
            {
                let index = element
                    .prev_siblings()
                    .filter_map(ElementRef::wrap)
                    .filter(|sibling| sibling.value().name() == "li")
                    .count()
                    + 1;
                format!("{index}.  ")
            } else {
                "•  ".to_owned()
            };
            job.append(&prefix, 0.0, style.format());
        }
        "img" => {
            if let Some(alt) = element.attr("alt").filter(|alt| !alt.trim().is_empty()) {
                job.append(alt, 0.0, style.format());
            }
        }
        _ => {}
    }
    for node in element.children() {
        match node.value() {
            Node::Element(_) => {
                if let Some(child) = ElementRef::wrap(node) {
                    append(child, style, job, blocks, depth + 1);
                }
            }
            Node::Text(text) if style.preserve_space => job.append(text, 0.0, style.format()),
            Node::Text(text) => {
                let mut normalized = String::new();
                let mut space = job.text.is_empty() || job.text.ends_with(char::is_whitespace);
                for character in text.chars() {
                    if character.is_whitespace() && character != '\u{a0}' {
                        if !space {
                            normalized.push(' ');
                        }
                        space = true;
                    } else {
                        normalized.push(character);
                        space = false;
                    }
                }
                job.append(&normalized, 0.0, style.format());
            }
            _ => {}
        }
    }
    if matches!(tag, "th" | "td") {
        job.append("    ", 0.0, style.format());
    }
    if block {
        flush(job, blocks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_html_as_formatted_blocks_without_active_content() {
        let blocks = rich_html(
            "<h2>Situation</h2><p>One &amp; <strong>two</strong>.</p><script>hidden</script><ol><li>Three</li><li>Four</li></ol>",
        );
        let text: Vec<_> = blocks.iter().map(|block| block.text.as_str()).collect();
        assert_eq!(text, ["Situation", "One & two.", "1.  Three", "2.  Four"]);
        assert!(
            blocks[0].sections[0].format.font_id.size > blocks[1].sections[0].format.font_id.size
        );
        assert!(
            blocks[1]
                .sections
                .iter()
                .any(|section| section.format.font_id.family == FontFamily::Name("heading".into()))
        );
    }
}
