//! The YML product feed (`[feed] yml`): the shop, currency, categories and
//! offers, written page by page as the response streams, so a large catalog
//! is never held in memory. Text from the catalog is XML-escaped and stripped
//! of characters XML 1.0 does not allow.

use axum::body::{Body, Bytes};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use bystrex_db::catalog::{currency, feed};
use bystrex_db::{Db, DbError};
use futures_util::stream;

use crate::error_page;
use crate::state::AppState;

/// Text for XML: escaped, without control characters.
fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

/// An absolute address of a site path; other addresses are not put in the feed.
fn absolute(base: &str, url: &str) -> Option<String> {
    (url.starts_with('/') && !url.starts_with("//")).then(|| format!("{base}{url}"))
}

struct Head {
    name: String,
    company: String,
    base: String,
    currency: String,
}

async fn head(db: &Db, h: &Head) -> Result<String, DbError> {
    let date = feed::date(db).await?;
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<yml_catalog date=\"{date}\">\n<shop>\n\
         <name>{}</name>\n<company>{}</company>\n<url>{}/</url>\n\
         <currencies><currency id=\"{}\" rate=\"1\"/></currencies>\n<categories>\n",
        xml(&h.name),
        xml(&h.company),
        xml(&h.base),
        xml(&h.currency),
    );
    for c in feed::categories(db).await? {
        match c.parent_id {
            Some(p) => out.push_str(&format!(
                "<category id=\"{}\" parentId=\"{p}\">{}</category>\n",
                c.id,
                xml(&c.name)
            )),
            None => out.push_str(&format!(
                "<category id=\"{}\">{}</category>\n",
                c.id,
                xml(&c.name)
            )),
        }
    }
    out.push_str("</categories>\n<offers>\n");
    Ok(out)
}

fn offer(o: &feed::Offer, h: &Head) -> String {
    let mut out = format!("<offer id=\"{}\" available=\"{}\"", o.id, o.available);
    if let Some(g) = o.group_id {
        out.push_str(&format!(" group_id=\"{g}\""));
    }
    out.push('>');
    if let Some(url) = o.url.as_deref().and_then(|u| absolute(&h.base, u)) {
        out.push_str(&format!("<url>{}</url>", xml(&url)));
    }
    out.push_str(&format!(
        "<price>{}</price><currencyId>{}</currencyId>",
        bystrex_commerce::receipt::amount_text(o.price, &h.currency),
        xml(&h.currency)
    ));
    if let Some(c) = o.category_id {
        out.push_str(&format!("<categoryId>{c}</categoryId>"));
    }
    out.push_str(&format!("<name>{}</name>", xml(&o.name)));
    if let Some(d) = &o.description {
        let d: String = d.chars().take(3000).collect();
        out.push_str(&format!("<description>{}</description>", xml(&d)));
    }
    out.push_str("</offer>\n");
    out
}

enum Step {
    Head,
    Offers(i64),
    Done,
}

/// The feed at `path`, if it is the configured feed address.
pub(crate) async fn serve(state: &AppState, path: &str) -> Option<Response> {
    let site = state.site().await;
    let config = &site.project.config;
    let wanted = config.feed.yml.as_deref()?;
    if path != wanted || !config.modules.catalog {
        return None;
    }
    let s = config.site();
    let db = state.db().clone();
    let currency = match currency::base(&db).await {
        Ok(c) => c.unwrap_or_else(|| "RUB".to_owned()),
        Err(error) => {
            tracing::error!(%error, "feed");
            return Some(error_page::plain(StatusCode::INTERNAL_SERVER_ERROR));
        }
    };
    let h = Head {
        name: s.name.clone(),
        company: config
            .feed
            .company
            .clone()
            .unwrap_or_else(|| s.name.clone()),
        base: s.base_url.trim_end_matches('/').to_owned(),
        currency,
    };
    drop(site);
    let body = stream::unfold((Step::Head, db, h), |(step, db, h)| async move {
        let chunk = match step {
            Step::Done => return None,
            Step::Head => head(&db, &h).await.map(|t| (t, Step::Offers(0))),
            Step::Offers(after) => {
                feed::offers(&db, &h.currency, after)
                    .await
                    .map(|(page, next)| {
                        let mut text: String = page.iter().map(|o| offer(o, &h)).collect();
                        match next {
                            Some(n) => (text, Step::Offers(n)),
                            None => {
                                text.push_str("</offers>\n</shop>\n</yml_catalog>\n");
                                (text, Step::Done)
                            }
                        }
                    })
            }
        };
        match chunk {
            Ok((text, next)) => Some((Ok::<_, std::io::Error>(Bytes::from(text)), (next, db, h))),
            // The response has begun: a cut feed is invalid XML, which readers reject.
            Err(error) => {
                tracing::error!(%error, "feed");
                Some((
                    Err(std::io::Error::other(error.to_string())),
                    (Step::Done, db, h),
                ))
            }
        }
    });
    Some(
        (
            [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
            Body::from_stream(body),
        )
            .into_response(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn xml_text_is_escaped() {
        assert_eq!(super::xml("a<b>&\"'\u{1}"), "a&lt;b&gt;&amp;&quot;&apos;");
        assert_eq!(super::absolute("https://a.test", "javascript:x"), None);
    }
}
