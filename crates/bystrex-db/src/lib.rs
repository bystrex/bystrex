//! Bystrex data layer: SQLite, core migrations, repositories, import.
//!
//! Other crates access data only through this crate, so that
//! PostgreSQL can be added later. The internal table schema is our own.

pub mod api_keys;
pub mod backup;
pub mod catalog;
pub mod changes;
pub mod element_write;
pub mod elements;
pub mod error;
pub mod event_log;
pub mod forms;
pub mod getlist;
pub mod groups;
pub mod iblocks;
pub mod import;
pub mod mail;
pub mod media;
pub mod memo;
mod migrations;
pub mod paths;
pub mod pool;
pub mod project_import;
pub mod queue;
pub mod references;
pub mod sale;
pub mod schema_plan;
pub mod section_write;
pub mod sections;
pub mod security_filter;
pub mod sessions;
pub mod socserv;
pub mod stop_list;
pub mod urls;
pub mod user_options;
pub mod users;
pub mod webhooks;

pub use error::DbError;
pub use pool::Db;
