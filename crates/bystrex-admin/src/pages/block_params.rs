//! The "Block parameters" dialog: opened from the block frame
//! in edit mode. "Save" rewrites the `block(...)` call in the page file
//! or site template file: parameters live in the file text, not in the database.

use std::path::PathBuf;

use axum::response::Response;
use bystrex_core::block_call::{self, Arg, BlockCall};
use bystrex_core::block_params::{self, BlockInfo, Kind, Param};
use bystrex_db::groups;
use serde_json::Value as Json;

use super::schema_files as sf;
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Choice, Field, FormView, Tab};

const NO_RIGHTS: &str = "Insufficient permissions for the script.";
const SAVE_FAILED: &str = "Error saving the script file.";

/// Editing site files requires permission `W` on the "Structure management" module.
async fn can_write(page: &Page<'_>) -> Result<bool, AdminError> {
    Ok(super::structure::letter(page).await? >= groups::FULL_MODULE)
}

/// The file with the call: a page from `pages/` or a site template file.
fn source_path(page: &Page<'_>, file: &str) -> Option<PathBuf> {
    let project = &page.site.project;
    let inside = file.starts_with("pages/")
        || file.starts_with(&format!("{}/", bystrex_core::areas::AREAS))
        || file.starts_with(&format!("{}/", project.template_rel()));
    let safe = file.split('/').all(|s| {
        !s.is_empty()
            && !s.contains('\\')
            && (!s.starts_with('.') || s == bystrex_core::layout::DEFAULT_COMPONENT_TEMPLATE)
    });
    let ext = file.ends_with(".html") || file.ends_with(".md");
    let path = project.root.join(file);
    (inside && safe && ext && path.is_file()).then_some(path)
}

/// Site page address to return to: only a path on this site.
fn back_url(query: &Params) -> String {
    let back = query.text("back");
    if back.starts_with('/') && !back.starts_with("//") && !back.contains('\\') {
        back
    } else {
        "/".to_owned()
    }
}

fn given_args(raw: &str) -> Vec<(String, Json)> {
    match serde_json::from_str::<Json>(raw) {
        Ok(Json::Object(map)) => map.into_iter().collect(),
        _ => Vec::new(),
    }
}

fn dialog_url(file: &str, block: &str, args: &[(String, Arg)], back: &str) -> String {
    let json: serde_json::Map<String, Json> = args
        .iter()
        .map(|(k, v)| {
            let value = match v {
                Arg::Str(s) => Json::from(s.clone()),
                Arg::Int(n) => Json::from(*n),
                Arg::Bool(b) => Json::from(*b),
                Arg::Raw(_) => Json::Null,
            };
            (k.clone(), value)
        })
        .collect();
    format!(
        "{}?file={}&block={}&args={}&back={}",
        urls::page("block_params.php"),
        enc(file),
        enc(block),
        enc(&Json::Object(json).to_string()),
        enc(back)
    )
}

fn choices(page: &Page<'_>, kind: Kind) -> Vec<Choice> {
    let project = &page.site.project;
    match kind {
        Kind::Iblock => project
            .iblocks
            .iter()
            .map(|s| Choice::new(s.code(), format!("{} [{}]", s.header.name, s.code())))
            .collect(),
        Kind::Menu => project
            .menus
            .keys()
            .map(|name| Choice::new(name, name))
            .collect(),
        Kind::Form => project
            .forms
            .iter()
            .map(|(code, form)| Choice::new(code, format!("{} [{code}]", form.name)))
            .collect(),
        Kind::Number { .. } => Vec::new(),
    }
}

fn field(page: &Page<'_>, param: &Param, value: Option<&Arg>, writable: bool) -> Field {
    let text = value.map(Arg::text).unwrap_or_default();
    if !writable {
        return Field::readonly(param.title, text);
    }
    if let Some(Arg::Raw(_)) = value {
        return Field::new("text", param.key, param.title)
            .value(text)
            .hint("template expression");
    }
    let field = match param.kind {
        Kind::Number { .. } => Field::new("number", param.key, param.title),
        kind => Field::new("select", param.key, param.title).options(choices(page, kind)),
    };
    field.value(text).required(param.required)
}

fn view(
    page: &Page<'_>,
    file: &str,
    info: &BlockInfo,
    call: Option<&BlockCall>,
    writable: bool,
    errors: Vec<String>,
) -> FormView {
    let back = back_url(&page.req.query);
    let mut tabs = vec![Tab::new(
        "edit0",
        "Block",
        vec![
            Field::readonly("Block", format!("{} (bx:{})", info.title, info.name)),
            Field::readonly("Description", info.description),
            Field::readonly("File", file),
        ],
    )];
    if let Some(call) = call {
        let mut groups: Vec<_> = info.params.iter().map(|p| p.group).collect();
        groups.sort_by_key(|g| g.sort);
        groups.dedup();
        for (n, group) in groups.iter().enumerate() {
            let fields = info
                .params
                .iter()
                .filter(|p| p.group == *group)
                .map(|p| field(page, p, call.arg(p.key), writable))
                .collect();
            tabs.push(Tab::new(&format!("edit{}", n + 1), group.title, fields));
        }
    }
    FormView {
        title: format!("Block parameters \"{}\"", info.title),
        tabs,
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        back_url: back,
        active_tab: if call.is_some() { "edit1" } else { "edit0" }.into(),
        ..FormView::default()
    }
}

/// New call arguments from the form: described parameters from the form, others as they were.
fn args_from(
    page: &Page<'_>,
    info: &BlockInfo,
    call: &BlockCall,
) -> (Vec<(String, Arg)>, Vec<String>) {
    let form = &page.req.form;
    let mut args = call.args.clone();
    let mut errors = Vec::new();
    for param in info.params {
        let text = form.text(param.key).trim().to_owned();
        let old = call.arg(param.key);
        let value = match (old, param.kind) {
            (Some(Arg::Raw(expr)), _) if *expr == text => continue,
            _ if text.is_empty() => {
                if param.required {
                    errors.push(format!("Parameter \"{}\" is not filled in.", param.title));
                }
                None
            }
            (_, Kind::Number { min, max }) => match text.parse::<i64>() {
                Ok(n) if (min..=max).contains(&n) => Some(Arg::Int(n)),
                _ => {
                    errors.push(format!(
                        "\"{}\": a number from {min} to {max}.",
                        param.title
                    ));
                    continue;
                }
            },
            (_, kind) => {
                if !choices(page, kind).iter().any(|c| c.value == text) {
                    errors.push(format!(
                        "\"{}\": there is no value \"{text}\".",
                        param.title
                    ));
                    continue;
                }
                Some(Arg::Str(text))
            }
        };
        match (args.iter().position(|(k, _)| k == param.key), value) {
            (Some(i), Some(v)) => args[i].1 = v,
            (Some(i), None) => {
                args.remove(i);
            }
            (None, Some(v)) => args.push((param.key.to_owned(), v)),
            (None, None) => {}
        }
    }
    (args, errors)
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let query = &page.req.query;
    let (file, block) = (query.text("file"), query.text("block"));
    let info = block_params::info(&block).ok_or(AdminError::NotFound)?;
    let path = source_path(page, &file).ok_or(AdminError::NotFound)?;
    let writable = can_write(page).await?;
    let text =
        std::fs::read_to_string(&path).map_err(|e| AdminError::Internal(format!("{file}: {e}")))?;
    let given = given_args(&query.text("args"));
    let calls = block_call::find(&text);
    let Some(call) = calls.iter().find(|c| c.matches(&block, &given)) else {
        let error = format!(
            "The block call was not found in file {file}: the file has changed. Reload the site page."
        );
        return page
            .form(&view(page, &file, info, None, false, vec![error]))
            .await;
    };
    let rights = if writable {
        Vec::new()
    } else {
        vec![NO_RIGHTS.to_owned()]
    };
    if !page.req.is_post() {
        return page
            .form(&view(page, &file, info, Some(call), writable, rights))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let (args, mut errors) = args_from(page, info, call);
    let updated = block_call::rewrite(&text, call, &args);
    if errors.is_empty() {
        if let Err(e) = minijinja::Environment::new().template_from_str(&updated) {
            errors = vec![SAVE_FAILED.to_owned(), e.to_string()];
        }
    }
    if errors.is_empty() {
        errors = match sf::save(page, &[(&path, Some(updated))]).await {
            Ok(Ok(_)) => Vec::new(),
            Ok(Err(found)) => std::iter::once(SAVE_FAILED.to_owned())
                .chain(found)
                .collect(),
            Err(e) => vec![SAVE_FAILED.to_owned(), e.to_string()],
        };
    }
    if !errors.is_empty() {
        return page
            .form(&view(page, &file, info, Some(call), true, errors))
            .await;
    }
    page.log(
        super::structure::MODULE,
        "block.params",
        "file",
        &file,
        info.name,
    )
    .await?;
    let back = back_url(query);
    let to = if page.req.form.has("apply") {
        format!("{}&saved=Y", dialog_url(&file, &block, &args, &back))
    } else {
        back
    };
    Ok(see_other(&to))
}
