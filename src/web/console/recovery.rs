//! Only the original source references and plan identity are persisted.
//! Every retry resolves current library data, console settings and capacity.
use super::*;
use crate::db::Db;

#[derive(Serialize, Deserialize)]
pub(super) struct Batch {
    console: u32,
    host: String,
    port: u16,
    request: SendReq,
    #[serde(default)]
    aurora: String,
    #[serde(default)]
    origin: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Item {
    name: String,
    source: String,
    output: String,
    disc: Option<i64>,
    fingerprint: String,
    #[serde(default)]
    title_id: Option<String>,
    #[serde(default)]
    cover_rom: Option<u64>,
    #[serde(default)]
    covered: bool,
    pub state: String,
    pub error: Option<String>,
}

fn fingerprint(e: &send::Entry) -> String {
    use sha1::{Digest, Sha1};
    let mut identity = json!([
        e.title_id,
        e.disc,
        e.selected_discs,
        e.source_path,
        e.package_paths,
        e.source_bytes,
        e.output,
        e.work.as_ref().and_then(|w| w.expected_media_id.as_ref())
    ]);
    if let Some(source) = &e.catalog_source {
        identity.as_array_mut().unwrap().push(json!(source));
    }
    if let Some(remote) = e.work.as_ref().and_then(|w| w.romm.as_ref()) {
        identity
            .as_array_mut()
            .unwrap()
            .push(json!([remote.key, remote.download, remote.member]));
    }
    format!("{:x}", Sha1::digest(identity.to_string()))
}

impl Batch {
    pub fn new(mut request: SendReq, console: &Console, plan: &send::Plan) -> Self {
        request.dest = Some(plan.dest.clone());
        request.checksum_readback = Some(console.transfer.checksum_readback);
        Self {
            console: console.id,
            host: console.host.clone(),
            port: console.port,
            aurora: console.aurora_path.clone(),
            origin: crate::romm::Config::env().map(|c| c.key()),
            request,
            items: plan
                .entries
                .iter()
                .map(|e| Item {
                    name: e.name.clone(),
                    source: e.source_path.clone(),
                    output: e.output.clone(),
                    disc: e.disc,
                    fingerprint: fingerprint(e),
                    title_id: e.title_id.clone(),
                    cover_rom: e.cover_rom,
                    covered: false,
                    state: "pending".into(),
                    error: None,
                })
                .collect(),
        }
    }

    pub fn save(&self, db: &Db, job: u64) -> Result<(), Error> {
        let data = serde_json::to_string(self).map_err(|e| Error::backend(e.to_string()))?;
        db.with(|c| {
            if c.execute(
                "UPDATE job_history SET recovery=?1 WHERE id=?2",
                rusqlite::params![data, job as i64],
            )? != 1
            {
                return Err(Error::backend("No job record for recovery"));
            }
            Ok(())
        })
    }

    pub fn selected(&self) -> artwork::Selection {
        let mut selection = artwork::Selection::new();
        if self.request.artwork != artwork::Mode::Off {
            for item in &self.items {
                if item.state == "done"
                    && !item.covered
                    && let Some(t) = &item.title_id
                {
                    selection
                        .entry(t.to_ascii_uppercase())
                        .and_modify(|v| {
                            if *v != item.cover_rom {
                                *v = None
                            }
                        })
                        .or_insert(item.cover_rom);
                }
            }
        }
        selection
    }
    pub fn record_covers(&mut self, rows: &[Value]) {
        for item in &mut self.items {
            if let Some(t) = &item.title_id
                && rows
                    .iter()
                    .any(|r| r["ok"] == true && r["title_id"] == t.to_ascii_uppercase())
            {
                item.covered = true;
            }
        }
    }
    fn retry(&self, selector: &str) -> ApiResult<(SendReq, Vec<&Item>)> {
        let index = selector.parse::<usize>().ok();
        let keep = |i: usize| {
            (selector == "all" || index == Some(i))
                && self.items.get(i).is_some_and(|e| e.state != "done")
        };
        let selected: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(i, _)| keep(*i))
            .map(|(_, e)| e)
            .collect();
        if selected.is_empty() {
            return Err(ApiError::bad("No unfinished transfer selected"));
        }
        let mut req = self.request.clone();
        req.replace = false;
        req.repair = false;
        req.after_copy = Default::default();
        req.artwork = Default::default();
        let folders = req.folder.as_ref().map_or(0, |f| f.select.len());
        if folders + req.items.len() != self.items.len() {
            return Err(ApiError::bad("Missing source reference"));
        }
        if let Some(f) = &mut req.folder {
            f.select = std::mem::take(&mut f.select)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| keep(*i))
                .map(|(_, v)| v)
                .collect();
            if f.select.is_empty() {
                req.folder = None;
            }
        }
        req.items = std::mem::take(&mut req.items)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| keep(i + folders))
            .map(|(_, v)| v)
            .collect();
        let wanted = |id: &i64| req.items.iter().any(|r| r.item_id == *id);
        req.catalog_sources.retain(|id, _| wanted(id));
        req.packages.retain(|id, _| wanted(id));
        req.targets.retain(|id, _| wanted(id));
        Ok((req, selected))
    }
}

async fn load(st: &AppState, job: u64) -> ApiResult<Option<Batch>> {
    let j = st
        .jobs
        .get(job)
        .ok_or_else(|| ApiError::not_found("Unknown job"))?;
    if !matches!(
        j.status(),
        crate::jobs::Status::Done | crate::jobs::Status::Cancelled | crate::jobs::Status::Failed
    ) {
        return Ok(None);
    }
    let data: Option<String> = st
        .db
        .run(move |c| {
            Ok(c.query_row(
                "SELECT recovery FROM job_history WHERE id=?1",
                [job as i64],
                |r| r.get(0),
            )?)
        })
        .await?;
    data.map(|s| serde_json::from_str(&s).map_err(|_| ApiError::bad("Unreadable recovery record")))
        .transpose()
}

pub(super) async fn list(State(st): S, UrlPath(job): UrlPath<u64>) -> ApiResult<Json<Value>> {
    let Some(batch) = load(&st, job).await? else {
        return Ok(Json(json!({"items":[]})));
    };
    let items:Vec<_> = batch.items.iter().enumerate().filter(|(_,e)|e.state!="done")
        .map(|(index,e)|json!({"index":index,"name":e.name,"source":e.source,"output":e.output,"disc":e.disc,"state":e.state,"error":e.error})).collect();
    Ok(Json(
        json!({"items":items,"covers":batch.selected().values().flatten().count(),"replace":batch.request.artwork==artwork::Mode::Replace}),
    ))
}

async fn checked(
    st: &AppState,
    job: u64,
    index: String,
) -> ApiResult<(SendReq, Console, send::Plan)> {
    let batch = load(st, job)
        .await?
        .ok_or_else(|| ApiError::bad("No retry available for this job"))?;
    let (req, selected) = batch.retry(&index)?;
    let target = st.consoles.get(batch.console)?;
    if target.host != batch.host || target.port != batch.port {
        return Err(ApiError::bad(
            "The console address has changed. Review the selection on the Console page.",
        ));
    }
    let (c, plan) = plan_for(st, batch.console, &req).await?;
    if c.host != batch.host
        || c.port != batch.port
        || plan.entries.len() != selected.len()
        || plan
            .entries
            .iter()
            .zip(selected)
            .any(|(e, item)| fingerprint(e) != item.fingerprint)
    {
        return Err(ApiError::bad(
            "The source or destination changed. Review the selection on the Console page.",
        ));
    }
    Ok((req, c, plan))
}

pub(super) async fn preview(
    State(st): S,
    UrlPath((job, index)): UrlPath<(u64, String)>,
) -> ApiResult<Json<Value>> {
    let (_, _, plan) = checked(&st, job, index).await?;
    Ok(Json(json!(plan)))
}
pub(super) async fn start(
    State(st): S,
    UrlPath((job, index)): UrlPath<(u64, String)>,
) -> ApiResult<Json<Value>> {
    let (req, c, plan) = checked(&st, job, index).await?;
    Ok(Json(json!({"job":enqueue_send(&st,req,c,plan)?})))
}

pub(super) async fn covers(State(st): S, UrlPath(job): UrlPath<u64>) -> ApiResult<Json<Value>> {
    let mut batch = load(&st, job)
        .await?
        .ok_or_else(|| ApiError::bad("No artwork pending"))?;
    let c = st.consoles.get(batch.console)?;
    let mut selected = batch.selected();
    selected.retain(|_, v| v.is_some());
    if selected.is_empty()
        || c.host != batch.host
        || c.port != batch.port
        || c.aurora_path != batch.aurora
        || batch.origin.is_none()
        || batch.origin != crate::romm::Config::env().map(|c| c.key())
    {
        return Err(ApiError::bad(
            "No pending covers or console or RomM configuration changed",
        ));
    }
    let j = st
        .jobs
        .create(
            "console",
            "Retry Aurora covers",
            vec![format!("console:{}", c.id), format!("covers:{job}")],
        )
        .map_err(|_| ApiError::bad("Console busy"))?;
    let id = j.id;
    let db = st.db.clone();
    let root = st.cfg.config_dir.clone();
    st.jobs.spawn(j, move |j| async move {
        let rows = artwork::sync(&j, &c, &root, batch.request.artwork, selected).await;
        batch.record_covers(&rows);
        batch.save(&db, job)?;
        j.result("covers", json!({"artwork":rows}));
        if rows.iter().any(|r| r["ok"] != true) {
            return Err(Error::backend(format!(
                "Some covers still pending. Retry from job #{job} after an Aurora content scan."
            )));
        }
        Ok(())
    });
    Ok(Json(json!({"job":id})))
}
