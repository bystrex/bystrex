//! Admin pages. Names follow 1C-Bitrix (`iblock_element_admin.php`, ...).

mod api_keys;
mod area_edit;
mod backup;
mod block_params;
mod code_translit;
mod coupons;
mod currencies;
mod currency_rates;
mod desktop;
mod discounts;
mod element_catalog;
mod element_columns;
mod element_form;
mod element_group;
mod element_props;
mod element_site;
mod element_values;
mod elements;
mod exchange_log;
mod folder_edit;
mod form_edit;
mod forms;
mod group_form;
mod groups;
mod iblock;
mod iblock_edit;
mod iblock_form;
mod iblock_props;
mod iblock_types;
mod iblocks;
mod langs;
mod log;
mod mail_templates;
mod mail_types;
mod medialib;
mod medialib_collections;
mod menu_edit;
mod module_page;
mod module_settings;
mod orders;
mod page_edit;
mod page_props;
mod partner_modules;
mod reference_item;
mod references;
mod schema_files;
mod section_form;
mod sections;
mod security;
mod security_filter;
mod shipments;
mod site_form;
mod sites;
mod socserv;
mod stop_list;
mod structure;
mod user_form;
mod user_reauth;
mod user_socserv;
mod users;
mod webhooks;

use axum::http::StatusCode;
use axum::response::Response;
use bystrex_db::event_log::{self, Entry};
use bystrex_db::mail::Kind;
use bystrex_db::Db;
use bystrex_web::site::Site;
use minijinja::value::Serde;
use minijinja::{context, Value};

use crate::auth::Viewer;
use crate::error::AdminError;
use crate::view::{FormView, ListView};

use crate::{html_response, menu, ui, Admin, Req};
pub(crate) use schema_files::{iblocks_url, types_url};
pub(crate) use structure::structure_url;

/// Addresses of the "Mail and SMS events" sections for the menu.
/// "Services → Web forms": the form list and each form's results.
pub(crate) fn form_urls(site: &bystrex_web::site::Site) -> Vec<(String, String)> {
    let mut out = vec![("Form settings".to_owned(), forms::list_url())];
    out.extend(
        site.project
            .forms
            .iter()
            .map(|(code, form)| (format!("Results: {}", form.name), forms::results_url(code))),
    );
    out
}

/// "Proactive protection": `full` means with permission to change.
pub(crate) fn medialib_url() -> String {
    medialib::list_url(None)
}

/// "Content → Reference tables": permission module, list and each reference table's records.
pub(crate) fn reference_urls(site: &Site) -> (&'static str, Vec<(String, String)>) {
    let mut out = vec![("Reference table list".to_owned(), references::index_url())];
    out.extend(
        site.project
            .references
            .iter()
            .map(|r| (r.name.clone(), references::rows_url(&r.code))),
    );
    (references::MODULE, out)
}

pub(crate) fn webhooks_url() -> String {
    webhooks::list_url()
}

pub(crate) fn api_keys_url() -> String {
    api_keys::list_url()
}

pub(crate) fn security_urls(full: bool) -> Vec<(&'static str, String)> {
    security::urls(full)
}

/// Menu items: label and address.
type Links = [(&'static str, String); 2];

/// "Sites" and "Language settings" in the "Product settings" menu.
pub(crate) fn site_urls() -> (Links, Links) {
    (
        [
            ("Site list", sites::list_url()),
            ("Site templates", langs::templates_url()),
        ],
        langs::urls(),
    )
}

/// "Settings → Currencies": permission module and list address.
pub(crate) fn currencies_url() -> (&'static str, String) {
    (currencies::MODULE, currencies::list_url())
}

/// "Store → Orders": permission module and list address.
pub(crate) fn discounts_url() -> (&'static str, String) {
    (orders::MODULE, discounts::list_url())
}

pub(crate) fn orders_url() -> (&'static str, String) {
    (orders::MODULE, orders::list_url())
}

/// "Store → Settings → 1C exchange log": permission module and address.
pub(crate) fn exchange_log_url() -> (&'static str, String) {
    (exchange_log::MODULE, exchange_log::list_url())
}

/// "Social services" in "Module settings".
pub(crate) fn socserv_url() -> String {
    socserv::url()
}

pub(crate) fn mail_urls() -> [(&'static str, String); 3] {
    [
        (
            "Mail templates",
            mail_templates::list_url(Kind::Email, None),
        ),
        ("SMS templates", mail_templates::list_url(Kind::Sms, None)),
        ("Event types", mail_types::types_url()),
    ]
}

/// Everything a page needs: site, database, user, request.
pub(crate) struct Page<'a> {
    pub admin: &'a Admin,
    pub db: &'a Db,
    pub site: &'a Site,
    pub viewer: &'a Viewer,
    pub req: &'a Req,
}

pub(crate) async fn route(page: &Page<'_>) -> Result<Response, AdminError> {
    match page.req.page.as_str() {
        "" | "index.php" => desktop::show(page).await,
        "iblock_element_admin.php" | "iblock_list_admin.php" => elements::show(page).await,
        "iblock_element_edit.php" => element_form::show(page).await,
        "iblock_section_admin.php" => sections::show(page).await,
        "iblock_section_edit.php" => section_form::show(page).await,
        "iblock_type_admin.php" => iblock_types::list(page).await,
        "iblock_type_edit.php" => iblock_types::edit(page).await,
        "iblock_admin.php" => iblocks::show(page).await,
        "iblock_edit.php" => iblock_edit::show(page).await,
        "user_admin.php" => users::show(page).await,
        "user_edit.php" => user_form::show(page).await,
        "group_admin.php" => groups::show(page).await,
        "group_edit.php" => group_form::show(page).await,
        "event_log.php" => log::show(page).await,
        "dump.php" => backup::show(page).await,
        "fileman_medialib_admin.php" => medialib::list(page).await,
        "fileman_medialib_upload.php" => medialib::upload(page).await,
        "fileman_medialib_item_edit.php" => medialib::item(page).await,
        "fileman_medialib_collections.php" => medialib_collections::list(page).await,
        "fileman_medialib_collection_edit.php" => medialib_collections::edit(page).await,
        "rest_keys.php" => api_keys::list(page).await,
        "webhooks.php" => webhooks::list(page).await,
        "webhook_edit.php" => webhooks::edit(page).await,
        "webhook_log.php" => webhooks::log(page).await,
        "rest_key_edit.php" => api_keys::edit(page).await,
        "form_list.php" => forms::list(page).await,
        "security_panel.php" => security::panel(page).await,
        "security_log.php" => security::log(page).await,
        "security_filter.php" => security_filter::page(page).await,
        "security_stoplist.php" => stop_list::list(page).await,
        "security_stoplist_edit.php" => stop_list::edit(page).await,
        "form_edit.php" => form_edit::show(page).await,
        "form_result_list.php" => forms::results(page).await,
        "form_result_view.php" => forms::result(page).await,
        "message_admin.php" => mail_templates::list(page, Kind::Email).await,
        "message_edit.php" => mail_templates::edit(page, Kind::Email).await,
        "sms_template_admin.php" => mail_templates::list(page, Kind::Sms).await,
        "sms_template_edit.php" => mail_templates::edit(page, Kind::Sms).await,
        "type_admin.php" => mail_types::list(page).await,
        "type_edit.php" => mail_types::edit(page).await,
        "block_params.php" => block_params::show(page).await,
        "fileman_admin.php" => structure::show(page).await,
        "fileman_html_edit.php" => page_edit::show(page).await,
        "fileman_folder.php" => folder_edit::show(page).await,
        "fileman_menu_edit.php" => menu_edit::show(page).await,
        "settings.php" => module_settings::show(page).await,
        "partner_modules.php" => partner_modules::show(page).await,
        "site_admin.php" => sites::list(page).await,
        "site_edit.php" => sites::edit(page).await,
        "template_admin.php" => langs::templates(page).await,
        "lang_admin.php" => langs::languages(page).await,
        "culture_admin.php" => langs::cultures(page).await,
        "exchange_1c_log.php" => exchange_log::show(page).await,
        "currencies.php" => currencies::list(page).await,
        "sale_order.php" => orders::list(page).await,
        "sale_order_view.php" => orders::view(page).await,
        "sale_discount.php" => discounts::list(page).await,
        "sale_discount_edit.php" => discounts::edit(page).await,
        "sale_discount_coupons.php" => coupons::list(page).await,
        "sale_discount_coupon_edit.php" => coupons::add_page(page).await,
        "currency_edit.php" => currencies::edit(page).await,
        "currencies_rates.php" => currency_rates::list(page).await,
        "currency_rate_edit.php" => currency_rates::edit(page).await,
        "highloadblock_index.php" => references::index(page).await,
        "highloadblock_rows_list.php" => references::rows(page).await,
        "highloadblock_row_edit.php" => reference_item::edit(page).await,
        other => match crate::modules::by_page(page.site, other) {
            Some((package, name)) => module_page::show(page, package, name).await,
            None => Err(AdminError::NotFound),
        },
    }
}

impl Page<'_> {
    /// A page in the common layout: menu, user, form token.
    pub async fn render(
        &self,
        template: &str,
        title: &str,
        ctx: Value,
    ) -> Result<Response, AdminError> {
        let menu = menu::build(self.db, self.site, self.viewer).await?;
        let ctx = context! {
            title => title,
            menu => Value::from(Serde(&menu)),
            user => Value::from(Serde(&self.viewer.user)),
            sessid => &self.viewer.csrf,
            url => self.req.url(),
            site_name => &self.site.project.config.site().name,
            ..ctx
        };
        Ok(html_response(
            StatusCode::OK,
            ui::render(&self.admin.ui, template, ctx)?,
        ))
    }

    pub async fn list(&self, view: &ListView) -> Result<Response, AdminError> {
        self.render(
            "list.html",
            &view.title,
            context! { list => Value::from(Serde(view)) },
        )
        .await
    }

    pub async fn form(&self, view: &FormView) -> Result<Response, AdminError> {
        self.render(
            "form.html",
            &view.title,
            context! { form => Value::from(Serde(view)) },
        )
        .await
    }

    /// Writes a user action to the event log.
    pub async fn log(
        &self,
        module: &str,
        action: &str,
        kind: &str,
        id: impl ToString,
        description: impl Into<String>,
    ) -> Result<(), AdminError> {
        event_log::push(
            self.db,
            &Entry {
                user_id: Some(self.viewer.user.id),
                module,
                action,
                object_kind: kind,
                object_id: id.to_string(),
                description: description.into(),
            },
        )
        .await?;
        Ok(())
    }

    /// Main module permission of at least `letter`, otherwise denial.
    pub async fn require_main(&self, letter: char) -> Result<char, AdminError> {
        let have = bystrex_db::groups::module_letter(self.db, &self.viewer.groups, "main").await?;
        if have < letter {
            return Err(AdminError::Forbidden);
        }
        Ok(have)
    }
}
