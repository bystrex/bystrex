//! "Content → Media library" (`fileman_medialib_admin.php`): files with
//! thumbnails and a collection filter, upload (`fileman_medialib_upload.php`)
//! and the file card (`fileman_medialib_item_edit.php`). Collections are
//! in `medialib_collections.rs`. Permissions are the `fileman` module: R to view, W to change.

use axum::response::Response;
use bystrex_core::media::{self as core_media, Kind};
use bystrex_db::media::{self, Query, Upload};
use bystrex_db::{groups, DbError};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{
    Cell, Choice, Column, Field, FormView, Link, ListView, Pager, Row, RowAction, Tab,
};

pub(crate) const MODULE: &str = "fileman";
const PAGE_SIZE: u64 = 30;
const KINDS: [Kind; 5] = [
    Kind::Image,
    Kind::Video,
    Kind::Audio,
    Kind::Document,
    Kind::Archive,
];

pub(crate) async fn require(page: &Page<'_>, need: char) -> Result<char, AdminError> {
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < need {
        return Err(AdminError::Forbidden);
    }
    Ok(have)
}

pub(crate) fn list_url(collection: Option<i64>) -> String {
    let base = format!("{}?lang=ru", urls::page("fileman_medialib_admin.php"));
    match collection {
        Some(id) => format!("{base}&COLLECTION_ID={id}"),
        None => base,
    }
}

fn upload_url(collection: Option<i64>) -> String {
    let base = format!("{}?lang=ru", urls::page("fileman_medialib_upload.php"));
    match collection {
        Some(id) => format!("{base}&COLLECTION_ID={id}"),
        None => base,
    }
}

fn item_url(id: i64) -> String {
    format!(
        "{}?lang=ru&ID={id}",
        urls::page("fileman_medialib_item_edit.php")
    )
}

/// Human-readable file size.
fn human(bytes: i64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0).replace('.', ",")
    } else {
        format!("{:.1} MB", b / 1024.0 / 1024.0).replace('.', ",")
    }
}

fn kind_label(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|k| k.as_str() == kind)
        .map_or("File", |k| k.label())
}

/// Collections to pick from: nested ones are indented.
pub(crate) async fn collection_choices(page: &Page<'_>) -> Result<Vec<Choice>, AdminError> {
    Ok(media::collections(page.db)
        .await?
        .into_iter()
        .map(|(c, depth)| {
            Choice::new(
                c.id.to_string(),
                format!("{}{}", "· ".repeat(depth), c.name),
            )
        })
        .collect())
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let upload_dir = page.site.project.upload_dir();
    let q = &page.req.query;
    let collection_param = q.text("COLLECTION_ID");
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if let Some(item) = media::delete(page.db, &upload_dir, id).await? {
                page.log(MODULE, "media.delete", "media", id, &item.name)
                    .await?;
            }
        }
        return Ok(see_other(&page.req.url()));
    }
    let query = Query {
        collection: match collection_param.as_str() {
            "" => None,
            "0" => Some(None),
            id => Some(Some(id.parse().map_err(|_| AdminError::NotFound)?)),
        },
        kind: Some(q.text("KIND")).filter(|k| !k.is_empty()),
        search: q.text("q"),
    };
    let total = u64::try_from(media::count(page.db, &query).await?).unwrap_or(0);
    let number = q
        .int("PAGEN_1")
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(1)
        .clamp(1, total.div_ceil(PAGE_SIZE).max(1));
    let offset = u32::try_from((number - 1) * PAGE_SIZE).unwrap_or(u32::MAX);
    let items = media::list(
        page.db,
        &query,
        u32::try_from(PAGE_SIZE).unwrap_or(30),
        offset,
    )
    .await?;
    let collections = media::collections(page.db).await?;
    let rows = items
        .into_iter()
        .map(|item| {
            let edit = item_url(item.id);
            let mut actions = vec![
                RowAction::link("Edit", edit.clone()),
                RowAction::link("Open file", item.url()),
            ];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", item.id))
                        .confirm("Delete the file? Links to it on the site will stop working."),
                );
            }
            let collection = item
                .collection_id
                .and_then(|id| collections.iter().find(|(c, _)| c.id == id))
                .map(|(c, _)| c.name.clone())
                .unwrap_or_default();
            let size = match (item.width, item.height) {
                (Some(w), Some(h)) => format!("{}, {w}×{h}", human(item.size)),
                _ => human(item.size),
            };
            Row {
                id: item.id.to_string(),
                cells: vec![
                    if item.kind == Kind::Image.as_str() {
                        Cell::image(item.url(), &item.name)
                    } else {
                        Cell::text("")
                    },
                    Cell::link(&item.name, edit.clone()),
                    Cell::text(kind_label(&item.kind)),
                    Cell::text(size),
                    Cell::text(collection),
                    Cell::text(&item.created_at),
                    Cell::link(item.url(), item.url()),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let mut collection_options = vec![Choice::new("0", "Outside collections")];
    collection_options.extend(collection_choices(page).await?);
    let kind_options = KINDS
        .iter()
        .map(|k| Choice::new(k.as_str(), k.label()))
        .collect();
    let current = query.collection.flatten();
    let mut buttons = Vec::new();
    if writable {
        buttons.push(Link::new("Upload files", upload_url(current)));
    }
    buttons.push(Link::new(
        "Collections",
        super::medialib_collections::list_url(),
    ));
    let view = ListView {
        title: "Media library".into(),
        buttons,
        filter: vec![
            Field::new("select", "COLLECTION_ID", "Collection")
                .options(collection_options)
                .empty("(all)")
                .value(&collection_param),
            Field::new("select", "KIND", "Type")
                .options(kind_options)
                .empty("(any)")
                .value(q.text("KIND")),
            Field::new("text", "q", "Name, description, keywords").value(q.text("q")),
        ],
        filter_hidden: vec![Choice::new("lang", "ru")],
        reset_url: list_url(None),
        columns: [
            "",
            "Name",
            "Type",
            "Size",
            "Collection",
            "Uploaded (UTC)",
            "Address",
        ]
        .iter()
        .map(|t| Column {
            title: (*t).into(),
            sort_url: None,
            sorted: None,
        })
        .collect(),
        rows,
        pager: Some(Pager::new(number, PAGE_SIZE, total, |n| {
            format!(
                "{}&COLLECTION_ID={}&KIND={}&q={}&PAGEN_1={n}",
                list_url(None),
                enc(&collection_param),
                enc(&q.text("KIND")),
                enc(&q.text("q"))
            )
        })),
        ..ListView::default()
    };
    page.list(&view).await
}

fn upload_form(
    collection: &str,
    choices: Vec<Choice>,
    errors: Vec<String>,
    notice: Option<String>,
) -> FormView {
    FormView {
        title: "Upload to the media library".into(),
        tabs: vec![Tab::new(
            "edit1",
            "Files",
            vec![
                Field::new("file", "FILE", "Files")
                    .required(true)
                    .hint(format!(
                        "several allowed; up to {} MB each; {}",
                        core_media::MAX_SIZE / 1024 / 1024,
                        core_media::allowed()
                    )),
                Field::new("select", "COLLECTION_ID", "Collection")
                    .options(choices)
                    .empty("(outside collections)")
                    .value(collection),
                Field::new("textarea", "DESCRIPTION", "Description"),
            ],
        )],
        errors,
        notice,
        links: vec![Link::new("Media library", list_url(None))],
        back_url: list_url(None),
        active_tab: "edit1".into(),
        multipart: true,
        ..FormView::default()
    }
}

pub(crate) async fn upload(page: &Page<'_>) -> Result<Response, AdminError> {
    require(page, groups::FULL_MODULE).await?;
    let choices = collection_choices(page).await?;
    if !page.req.is_post() {
        let collection = page.req.query.text("COLLECTION_ID");
        return page
            .form(&upload_form(&collection, choices, Vec::new(), None))
            .await;
    }
    let form = &page.req.form;
    let collection_text = form.text("COLLECTION_ID");
    let collection = collection_text.parse::<i64>().ok();
    if let Some(id) = collection {
        media::collection(page.db, id)
            .await?
            .ok_or(AdminError::NotFound)?;
    }
    let description = form.text("DESCRIPTION");
    let upload_dir = page.site.project.upload_dir();
    let mut errors = Vec::new();
    let (mut added, mut repeated) = (0, 0);
    let files: Vec<_> = page
        .req
        .files
        .iter()
        .filter(|f| f.field == "FILE")
        .collect();
    if files.is_empty() {
        errors.push("No file selected.".to_owned());
    }
    for file in files {
        let upload = Upload {
            filename: &file.filename,
            data: &file.data,
            collection_id: collection,
            description: &description,
            user_id: Some(page.viewer.user.id),
        };
        match media::add(page.db, &upload_dir, &upload).await {
            Ok((_, true)) => repeated += 1,
            Ok((id, false)) => {
                added += 1;
                page.log(MODULE, "media.add", "media", id, &file.filename)
                    .await?;
            }
            Err(DbError::InvalidArgument(message)) => errors.push(message),
            Err(other) => return Err(other.into()),
        }
    }
    if errors.is_empty() && repeated == 0 {
        return Ok(see_other(&list_url(collection)));
    }
    let notice = (added + repeated > 0).then(|| {
        format!("Uploaded: {added}. Already in the library: {repeated} — not saved a second time.")
    });
    page.form(&upload_form(&collection_text, choices, errors, notice))
        .await
}

mod item;
pub(crate) use item::item;
