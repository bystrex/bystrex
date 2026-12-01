//! Media library file card: name, collection, description, replacement and deletion.

use axum::response::Response;
use bystrex_core::media::Kind;
use bystrex_db::media::{self, ItemInput};
use bystrex_db::{groups, DbError};

use super::{collection_choices, human, item_url, kind_label, list_url, require, MODULE};
use crate::pages::Page;
use crate::see_other;
use crate::view::{Field, FormView, Link, Tab};

use crate::error::AdminError;

pub(crate) async fn item(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let id = page.req.query.int("ID").ok_or(AdminError::NotFound)?;
    let item = media::get(page.db, id).await?.ok_or(AdminError::NotFound)?;
    let mut errors = Vec::new();
    let mut input = ItemInput {
        name: item.name.clone(),
        collection_id: item.collection_id,
        description: item.description.clone(),
        keywords: item.keywords.clone(),
    };
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let form = &page.req.form;
        input = ItemInput {
            name: form.text("NAME"),
            collection_id: form.text("COLLECTION_ID").parse().ok(),
            description: form.text("DESCRIPTION"),
            keywords: form.text("KEYWORDS"),
        };
        match media::update(page.db, id, &input).await {
            Ok(_) => {
                page.log(MODULE, "media.update", "media", id, &input.name)
                    .await?;
                let to = if form.has("apply") {
                    format!("{}&saved=Y", item_url(id))
                } else {
                    list_url(input.collection_id)
                };
                return Ok(see_other(&to));
            }
            Err(DbError::InvalidArgument(message)) => errors.push(message),
            Err(other) => return Err(other.into()),
        }
    } else if !writable {
        errors.push("Insufficient permissions to edit.".into());
    }
    let mut fields = Vec::new();
    if item.kind == Kind::Image.as_str() {
        fields.push(Field::new("image", "", "View").value(item.url()));
    }
    let size = match (item.width, item.height) {
        (Some(w), Some(h)) => format!("{}, {w}×{h} px", human(item.size)),
        _ => human(item.size),
    };
    fields.extend([
        Field::readonly("Address", item.url()),
        Field::readonly(
            "Type",
            format!("{} ({})", kind_label(&item.kind), item.mime),
        ),
        Field::readonly("Size", size),
        Field::readonly("Uploaded (UTC)", &item.created_at),
        Field::new("text", "NAME", "Name")
            .value(&input.name)
            .required(true),
        Field::new("select", "COLLECTION_ID", "Collection")
            .options(collection_choices(page).await?)
            .empty("(outside collections)")
            .value(
                input
                    .collection_id
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
            ),
        Field::new("textarea", "DESCRIPTION", "Description").value(&input.description),
        Field::new("text", "KEYWORDS", "Keywords")
            .value(&input.keywords)
            .hint("comma-separated; the list filter searches by them"),
    ]);
    page.form(&FormView {
        title: format!("File \"{}\"", item.name),
        tabs: vec![Tab::new("edit1", "File", fields)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![
            Link::new("Media library", list_url(item.collection_id)),
            Link::new("Open file", item.url()),
        ],
        back_url: list_url(item.collection_id),
        active_tab: "edit1".into(),
        ..FormView::default()
    })
    .await
}
