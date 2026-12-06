//! Loading the project for the server state: the structure, the database schema, the block
//! data source and the search index.

use std::path::Path;
use std::sync::Arc;

use bystrex_core::Project;
use bystrex_db::{iblocks, Db};

use crate::blocks::DbSource;
use crate::error::WebError;
use crate::indexer;
use crate::own_component::Scripts;
use crate::site::Site;
use crate::state::Mode;

pub(crate) async fn load_site(
    root: &Path,
    db: &Db,
    mode: Mode,
    server: bool,
    scripts: &Scripts,
    previous: Option<&Site>,
) -> Result<Site, WebError> {
    let (project, diagnostics) = match mode {
        Mode::Dev => Project::load_lenient(root),
        Mode::Serve => (Project::load(root)?, Vec::new()),
    };
    for diagnostic in diagnostics.iter().filter(|d| d.is_error()) {
        tracing::warn!("{diagnostic}");
    }
    if mode == Mode::Dev && server {
        match bystrex_core::codegen::write(&project) {
            Ok(changed) => {
                for path in changed {
                    tracing::info!("updated {}", path.display());
                }
            }
            Err(error) => tracing::warn!(%error, "agent hints not written"),
        }
    }
    db.set_utc_offset(project.config.site().utc_offset());
    // Additive schema changes are applied automatically.
    iblocks::sync(db, &project.iblocks, &project.config.site_dirs(), &[]).await?;
    // An enabled "Catalog" gets its tables at once, not with the first import.
    if project.config.modules.catalog {
        bystrex_db::catalog::ensure(db).await?;
    }
    if project.config.modules.shop {
        bystrex_db::sale::ensure(db).await?;
    }
    let previous = previous.and_then(|p| p.search.clone());
    let search = indexer::open(root, &project, db, previous).await;
    let source = Arc::new(DbSource {
        db: db.clone(),
        handle: tokio::runtime::Handle::current(),
        scripts: scripts.clone(),
        search: search.clone(),
        kept: crate::db_source::Kept::new(db),
    });
    let mut site = Site::build(project, diagnostics, source, false);
    for row in iblocks::list(db).await? {
        if let Some(index) = site
            .project
            .iblocks
            .iter()
            .position(|i| i.code() == row.code)
        {
            site.iblock_ids.insert(row.id, index);
        }
    }
    site.search = search;
    site.routes = Some(crate::resolve::Routes::new(db, crate::resolve::ROUTES));
    site.views = Some(crate::view::Views::new(db, crate::view::VIEWS));
    Ok(site)
}
