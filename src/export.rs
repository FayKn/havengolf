use std::fmt::Write as _;

use crate::model::{Evidence, Snapshot, web_url};

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn assessment(snapshot: &Snapshot) -> String {
    let title = escape(&snapshot.title);
    let mut html = format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"><title>{title}</title><style>
        body {{ margin: 3rem auto; padding: 0 1.25rem; max-width: 52rem; background: #f5f4ed; color: #172f29; font: 1rem/1.6 system-ui, sans-serif }}
        h1 {{ font-size: 2.8rem; line-height: 1.1; }} h2 {{ border-bottom: 1px solid #aebeb5; }} h3 {{ margin-bottom: .35rem; }}
        article {{ background: #fff; padding: 1rem 1.4rem; margin-block: 1rem; border-radius: .75rem; break-inside: avoid; overflow-wrap: anywhere }}
        p {{ white-space: pre-wrap; }} a {{ color: #005d45; }} small {{ color: #425c51; }}
        @media print {{ body {{ background: #fff; }} article {{ border: 1px solid #ccc; }} }}
        </style><main><header><small>HAVENGOLF · ASSESSMENT SNAPSHOT</small><h1>{title}</h1><p>{}</p></header>"#,
        escape(&snapshot.created)
    );
    let portfolio = &snapshot.portfolio;
    if !portfolio.goals.is_empty() {
        html.push_str("<section><h2>Learning goals</h2>");
        for goal in &portfolio.goals {
            let _ = write!(
                html,
                "<article id=\"goal-{}\"><h3>{}</h3><small>{}</small><p>{}</p></article>",
                goal.id,
                escape(&goal.title),
                goal.status.label(),
                escape(&goal.detail)
            );
        }
        html.push_str("</section>");
    }
    for collection in &portfolio.collections {
        let _ = write!(
            html,
            "<section><h2>{}</h2><small>{}</small><p>{}</p>",
            escape(&collection.title),
            escape(&collection.section),
            escape(&collection.reflection)
        );
        for evidence in portfolio
            .evidence
            .iter()
            .filter(|item| item.collection == Some(collection.id))
        {
            evidence_html(&mut html, evidence, snapshot);
        }
        html.push_str("</section>");
    }
    let mut unfiled = portfolio
        .evidence
        .iter()
        .filter(|item| item.collection.is_none())
        .peekable();
    if unfiled.peek().is_some() {
        html.push_str("<section><h2>Unfiled evidence</h2>");
        for item in unfiled {
            evidence_html(&mut html, item, snapshot);
        }
        html.push_str("</section>");
    }
    if !portfolio.feedback.is_empty() {
        html.push_str("<section><h2>Feedback log</h2>");
        for feedback in &portfolio.feedback {
            let _ = write!(
                html,
                "<article><h3>{}</h3><small>{}</small><p>{}</p>",
                escape(&feedback.person),
                escape(&feedback.recorded),
                escape(&feedback.note)
            );
            if let Some(item) = portfolio
                .evidence
                .iter()
                .find(|item| Some(item.id) == feedback.evidence)
            {
                let _ = write!(
                    html,
                    "<a href=\"#evidence-{}\">{}</a>",
                    item.id,
                    escape(&item.title)
                );
            }
            html.push_str("</article>");
        }
        html.push_str("</section>");
    }
    html.push_str("</main></html>");
    html
}

fn evidence_html(html: &mut String, evidence: &Evidence, snapshot: &Snapshot) {
    let _ = write!(
        html,
        "<article id=\"evidence-{}\"><h3>{}</h3><p>{}</p>",
        evidence.id,
        escape(&evidence.title),
        escape(&evidence.reflection)
    );
    if let Ok(url) = web_url(&evidence.url) {
        let _ = write!(
            html,
            "<p><a href=\"{}\" rel=\"noreferrer\">Open evidence link</a></p>",
            escape(url.as_str())
        );
    }
    if let Some(attachment) = &evidence.attachment {
        let name = escape(&attachment.name);
        let _ = write!(
            html,
            "<p><a download=\"{name}\" href=\"data:application/octet-stream;base64,{}\">Download {name}</a></p>",
            escape(&attachment.data)
        );
    }
    if !evidence.goals.is_empty() {
        html.push_str("<ul>");
        for goal in snapshot
            .portfolio
            .goals
            .iter()
            .filter(|goal| evidence.goals.contains(&goal.id))
        {
            let _ = write!(
                html,
                "<li><a href=\"#goal-{}\">{}</a></li>",
                goal.id,
                escape(&goal.title)
            );
        }
        html.push_str("</ul>");
    }
    html.push_str("</article>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Attachment, Workspace};
    use uuid::Uuid;

    #[test]
    fn export_escapes_text_and_includes_attachment() {
        let mut portfolio = Workspace::default().portfolio;
        portfolio.evidence.push(Evidence {
            id: Uuid::new_v4(),
            title: "<script>alert(1)</script>".into(),
            reflection: "A & B".into(),
            url: "https://example.org/?a=1&b=2".into(),
            collection: Some(portfolio.collections[0].id),
            goals: vec![],
            attachment: Some(Attachment {
                name: "notes.txt".into(),
                data: "aGk=".into(),
            }),
        });
        let html = assessment(&Snapshot {
            id: Uuid::new_v4(),
            title: "A < B".into(),
            created: "Test date".into(),
            portfolio,
        });
        assert!(html.contains("A &lt; B"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("a=1&amp;b=2"));
        assert!(html.contains("data:application/octet-stream;base64,aGk="));
    }
}
