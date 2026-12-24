//! Read-only comparison by default. The only optional remote write is the
//! per-title receipt. Do not run post-deployment actions or refresh the drive index.
use super::*;

#[derive(Deserialize)]
pub(super) struct Request {
    selection: SendReq,
    #[serde(default)]
    save_index: bool,
}

pub(super) async fn start(
    State(st): S,
    UrlPath(id): UrlPath<u32>,
    Json(req): Json<Request>,
) -> ApiResult<Json<Value>> {
    let Request {
        mut selection,
        save_index,
    } = req;
    if selection.targets.is_empty() || selection.items.is_empty() {
        return Err(ApiError::bad(
            "Select installed packages with a known release",
        ));
    }
    let (c, plan) = plan_for(&st, id, &selection).await?;
    // Comparing existing content does not require free space for a repair.
    let mut errors: Vec<_> = plan
        .problems
        .iter()
        .filter(|e| Some(*e) != plan.capacity.problem.as_ref())
        .cloned()
        .collect();
    for e in &plan.entries {
        errors.extend(e.problems.clone());
    }
    if !errors.is_empty() {
        return Err(ApiError::bad(errors.join("\n")));
    }
    selection.reviewed_console = Some((id, c.host.clone(), c.port));
    selection.repair = true;
    let job = st.jobs.create_queued(
        "console",
        &format!("Verify files on {}", c.name),
        transfer_resources(id, &plan),
    );
    let job_id = job.id;
    let config = st.cfg.config_dir.clone();
    let threads = st.settings.get().convert_threads as usize;
    let verify_job = move |job: Arc<crate::jobs::Job>| async move {
        let worker = job.clone();
        let reports = tokio::task::spawn_blocking(move || {
            let mut ftp = c.connect()?;
            ftp.job_id = Some(job_id);
            if save_index {
                ftp.manifest_dir = Some(config.join("deployments").join(id.to_string()));
            }
            let mut reports = vec![];
            let n = plan.entries.len();
            for (i, entry) in plan.entries.into_iter().enumerate() {
                let mut w = entry
                    .work
                    .ok_or_else(|| Error::validation("Missing verification plan"))?;
                w.temp_root = Some(console::pipeline::temp_root(&config));
                let ctl = Ctl {
                    cancelled: &|| worker.is_cancelled(),
                    progress: &|fraction, what| {
                        worker.progress(99. * (i as f32 + fraction) / n as f32);
                        worker.step(format!("{} of {n} · {} · {what}", i + 1, entry.name));
                    },
                };
                ctl.check()?;
                let report =
                    console::pipeline::prepared(&mut ftp, &w, &ctl, threads, |f, w, ctl| {
                        send::check_targets(f, w)?;
                        console::deployment::audit(
                            f,
                            &w.src,
                            &w.src_rel,
                            &w.dest,
                            &w.packages,
                            save_index,
                            ctl,
                        )
                    })?;
                worker.log(format!(
                    "{} · {} verified · {} missing · {} different · {} bytes to repair",
                    entry.name,
                    report.verified,
                    report.missing.len(),
                    report.different.len(),
                    report.upload_bytes
                ));
                reports.push(report);
            }
            ftp.quit();
            Ok::<_, Error>(reports)
        })
        .await
        .map_err(|e| Error::backend(e.to_string()))??;
        let bytes: u64 = reports.iter().map(|r| r.upload_bytes).sum();
        let missing: usize = reports.iter().map(|r| r.missing.len()).sum();
        let different: usize = reports.iter().map(|r| r.different.len()).sum();
        let verified: usize = reports.iter().map(|r| r.verified).sum();
        job.step(format!(
            "{verified} files verified · {missing} missing · {different} different"
        ));
        eprintln!(
            "{}",
            json!({"event":"console_verified","console":id,"job":job_id,"verified":verified,"missing":missing,"different":different,"upload_bytes":bytes,"save_index":save_index})
        );
        job.result("console_verify",json!({"console":id,"save_index":save_index,"reports":reports,"selection":selection,"verified":verified,"missing":missing,"different":different,"upload_bytes":bytes}));
        Ok(())
    };
    st.jobs.spawn(job, verify_job);
    Ok(Json(json!({"job":job_id})))
}
